import { useRef, type KeyboardEvent } from 'react'

export function RecentMenu({
  searches,
  onPick,
  onForget,
  onForgetAll,
  onLeave,
}: {
  searches: string[]
  onPick: (search: string) => void
  onForget: (search: string) => void
  onForgetAll: () => void
  onLeave: (shut: boolean) => void
}) {
  const list = useRef<HTMLUListElement>(null)

  const step = (e: KeyboardEvent<HTMLUListElement>) => {
    const picks = [...(list.current?.querySelectorAll<HTMLButtonElement>('[data-pick]') ?? [])]
    const at = picks.indexOf(document.activeElement as HTMLButtonElement)
    if (e.key === 'ArrowDown' && at < picks.length - 1) picks[at + 1]?.focus()
    else if (e.key === 'ArrowUp' && at > 0) picks[at - 1].focus()
    else if (e.key === 'ArrowUp') onLeave(false)
    else if (e.key === 'Escape') onLeave(true)
    else return
    e.preventDefault()
  }

  return (
    <div
      onMouseDown={(e) => e.preventDefault()}
      className="absolute inset-x-0 top-full z-40 mt-1.5 animate-rise overflow-hidden rounded-sheet bg-base-750 p-1.5 shadow-panel"
    >
      <div className="flex items-center justify-between pr-1 pl-2.5">
        <h2 id="recent-searches" className="text-[13px] font-semibold text-base-400">
          Recent
        </h2>
        <button
          type="button"
          onClick={onForgetAll}
          className="tap relative h-8 rounded-lg px-2 text-[13px] font-medium text-base-400 transition-colors hover:text-white pointer-coarse:h-11"
        >
          Clear
        </button>
      </div>
      <ul ref={list} aria-labelledby="recent-searches" onKeyDown={step}>
        {searches.map((search) => (
          <li key={search} className="flex items-stretch rounded-lg transition-colors hover:bg-base-700 focus-within:bg-base-700">
            <button
              type="button"
              data-pick
              onClick={() => onPick(search)}
              className="flex min-h-10 min-w-0 flex-1 items-center gap-3 rounded-l-lg px-2.5 text-left text-[15px] text-base-100 outline-none focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset pointer-coarse:min-h-11"
            >
              <ClockGlyph />
              <span className="truncate">{search}</span>
            </button>
            <button
              type="button"
              onClick={() => onForget(search)}
              aria-label={`Forget ${search}`}
              title="Forget this search"
              className="grid w-10 shrink-0 place-items-center rounded-r-lg text-base-500 outline-none transition-colors hover:text-white focus-visible:text-white focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset pointer-coarse:w-11"
            >
              <CrossGlyph />
            </button>
          </li>
        ))}
      </ul>
    </div>
  )
}

function ClockGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0 text-base-500" aria-hidden>
      <circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" strokeWidth="1.9" />
      <path d="M12 7.5V12l3 2" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" />
    </svg>
  )
}

function CrossGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-3.5" aria-hidden>
      <path d="m6 6 12 12M18 6 6 18" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
    </svg>
  )
}
