import { Component, useEffect, useState, useSyncExternalStore, type ReactNode } from 'react'
import { cx } from '../lib/format'
import { playingNow } from '../lib/miniplayer'
import { reach } from '../lib/reach'
import { buttonClass } from '../lib/ui'
import { reloadOnce } from '../lib/version'

const STALE_CHUNK = /dynamically imported module|Importing a module script failed|error loading dynamically/i

interface Back {
  href: string
  label: string
}

export class ErrorBoundary extends Component<
  { children: ReactNode; resetKey?: string; back?: Back },
  { error: Error | null; key?: string }
> {
  state: { error: Error | null; key?: string } = { error: null, key: this.props.resetKey }

  static getDerivedStateFromError(error: Error) {
    return { error }
  }

  static getDerivedStateFromProps(props: { resetKey?: string }, state: { key?: string }) {
    return props.resetKey !== state.key ? { error: null, key: props.resetKey } : null
  }

  render() {
    const { error } = this.state
    if (!error) return this.props.children
    return <Failed error={error} back={this.props.back} />
  }
}

function Failed({ error, back }: { error: Error; back?: Back }) {
  const gone = useSyncExternalStore(reach.subscribe, reach.gone)
  const missing = STALE_CHUNK.test(error.message)
  const [asked, setAsked] = useState(false)
  useEffect(() => {
    if (!missing || gone) return
    let left = false
    void reach.check().then((answered) => {
      if (left) return
      setAsked(true)
      if (answered && !playingNow()) reloadOnce()
    })
    return () => {
      left = true
    }
  }, [missing, gone])
  if (missing && gone) {
    return (
      <div role="alert" className="grid min-h-[50vh] place-items-center p-6 text-center">
        <div className="max-w-md">
          <p className="text-base font-medium text-white">Can't reach Yoru</p>
          <p className="mt-1.5 text-sm text-base-400">This page opens by itself once it answers.</p>
          {back && (
            <a href={back.href} className={cx(buttonClass('secondary'), 'mt-4')}>
              {back.label}
            </a>
          )}
        </div>
      </div>
    )
  }
  if (missing && !asked) return null
  return (
    <div role="alert" className="grid min-h-[50vh] place-items-center p-6 text-center">
      <div className="max-w-md">
        <p className="text-base font-medium text-white">{missing ? 'Yoru was updated' : 'This page hit a problem'}</p>
        <p className="mt-1.5 text-sm text-base-400">
          {missing ? 'Reload to pick up the new version.' : 'Reloading usually fixes it.'}
        </p>
        {!missing && (
          <details className="mt-2 text-xs text-base-500">
            <summary className="cursor-pointer">Details</summary>
            <p className="mt-1 break-words">{error.message.slice(0, 300)}</p>
          </details>
        )}
        <div className="mt-4 flex flex-wrap justify-center gap-2">
          <button onClick={() => window.location.reload()} className={buttonClass('primary')}>
            Reload
          </button>
          <a href={back?.href ?? '/'} className={buttonClass('secondary')}>
            {back?.label ?? 'Go home'}
          </a>
        </div>
      </div>
    </div>
  )
}
