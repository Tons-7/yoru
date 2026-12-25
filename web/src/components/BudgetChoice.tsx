import type { BudgetChoice } from '../lib/budgetChoice'
import { bytes } from '../lib/format'
import { episodeCount } from '../lib/shelf'
import { Button } from './ui'

export function BudgetAsk({ choice }: { choice: BudgetChoice }) {
  const { asking, accept, cancel } = choice
  if (!asking) return null
  const leave = (from: Element, then: () => void) => {
    from
      .closest('[data-row], section')
      ?.querySelector<HTMLElement>('[data-control] [role="combobox"], [data-control] [role="radio"][aria-checked="true"]')
      ?.focus()
    then()
  }
  return (
    <div
      role="group"
      aria-label="Smaller budget"
      tabIndex={-1}
      className="flex flex-wrap items-center justify-end gap-2 outline-none"
      onKeyDown={(e) => {
        if (e.key !== 'Escape') return
        e.preventDefault()
        e.stopPropagation()
        leave(e.currentTarget, cancel)
      }}
    >
      <span className="text-[13px] text-base-300 max-sm:basis-full">
        {`Staying under ${bytes(Number(asking.budget))} deletes ${episodeCount(asking.episodes)} (${bytes(asking.bytes)}).`}
      </span>
      <Button variant="danger" size="sm" onClick={(e) => leave(e.currentTarget, accept)}>
        Delete {episodeCount(asking.episodes)}
      </Button>
      <Button size="sm" onClick={(e) => leave(e.currentTarget, cancel)} autoFocus>
        Cancel
      </Button>
    </div>
  )
}
