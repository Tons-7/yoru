import { bytes } from '../lib/format'
import type { AutoDeleteChoice } from '../lib/autoDelete'
import { Button } from './ui'

export function AutoDeleteAsk({ choice }: { choice: AutoDeleteChoice }) {
  const { asking, busy, keep, remove, cancel } = choice
  if (!asking) return null
  const what = asking.episodes === 1 ? '1 watched episode is' : `${asking.episodes} watched episodes are`
  return (
    <div
      role="group"
      aria-label="Already watched episodes"
      className="flex flex-wrap items-center justify-end gap-2"
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return
        e.preventDefault()
        e.stopPropagation()
        cancel()
      }}
    >
      <span className="text-xs text-base-400 max-sm:basis-full">
        {what} here already ({bytes(asking.bytes)})
      </span>
      <Button variant="danger" size="sm" onClick={remove} disabled={busy}>
        Delete them
      </Button>
      <Button size="sm" onClick={() => void keep()} disabled={busy} autoFocus>
        Keep them
      </Button>
      <Button variant="ghost" size="sm" onClick={cancel} disabled={busy}>
        Cancel
      </Button>
    </div>
  )
}
