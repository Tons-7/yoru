import { useEffect, type ReactNode } from 'react'
import { cx } from '../lib/format'
import { PageHeader, Segmented } from './ui'

let justUsed = false

export function ViewSwitch<T extends string>({
  options,
  value,
  onChange,
  className,
}: {
  options: ReadonlyArray<{ value: T; label: string }>
  value: T
  onChange: (value: T) => void
  className?: string
}) {
  useEffect(() => {
    if (!justUsed) return
    justUsed = false
    if (document.activeElement && document.activeElement !== document.body) return
    document
      .querySelector<HTMLElement>('[role="radiogroup"][aria-label="View"] [aria-checked="true"]')
      ?.focus({ preventScroll: true })
  }, [value])
  const change = (next: T) => {
    justUsed = next !== value
    onChange(next)
  }
  return <Segmented label="View" options={options} value={value} onChange={change} full className={cx('min-w-0', className)} />
}

export function SwitchHeader({
  title,
  meta,
  switcher,
  actions,
  beside = false,
}: {
  title: string
  meta?: ReactNode
  switcher: ReactNode
  actions?: ReactNode
  beside?: boolean
}) {
  if (beside) {
    return (
      <div className="flex flex-wrap items-end gap-4">
        <h1 className="page-title">{title}</h1>
        <div className="max-sm:basis-full">{switcher}</div>
        {actions && <div className="flex flex-wrap items-center gap-2 max-sm:basis-full sm:ml-auto">{actions}</div>}
      </div>
    )
  }
  return (
    <div className="flex flex-wrap items-end gap-x-4 gap-y-4">
      <PageHeader title={title} meta={meta} />
      <div className="max-sm:order-last max-sm:basis-full sm:ml-auto">{switcher}</div>
      {actions && <div className="flex flex-wrap items-center gap-2 max-sm:ml-auto">{actions}</div>}
    </div>
  )
}
