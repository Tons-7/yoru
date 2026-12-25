import { bytes } from '../lib/format'
import type { SetupProgress } from '../lib/queries'
import { ProgressBar } from './ui'

export function ComponentState({
  progress,
  present,
  manual,
  restart,
  version,
  latest,
  onInstall,
  pending,
  requestError,
}: {
  progress?: SetupProgress
  present: boolean
  manual?: string
  restart?: boolean
  version?: string
  latest?: string
  onInstall?: () => void
  pending: boolean
  requestError?: string
}) {
  const update = present && !!latest && !!version && latest !== version
  const gone = !present && progress?.stage === 'done'
  if (present && progress?.stage === 'done' && progress.unchecked && (!update || progress.version === latest)) {
    return <p className="mt-2 text-xs text-amber-200">Installed, but not checked: no checksum was published.</p>
  }
  if (present && progress?.stage !== 'failed' && !update) return null
  if (present && progress?.stage === 'done' && (!update || progress.version === latest)) {
    return <p className="mt-2 text-xs text-emerald-300">Installed</p>
  }

  if (manual && onInstall) {
    return (
      <div className="mt-2">
        <p className="mb-1 text-xs text-base-400">Install it, then {restart ? 'restart Yoru' : 'reload'}:</p>
        <code className="select-all rounded bg-base-800 px-2 py-1 text-xs text-base-100">{manual}</code>
      </div>
    )
  }

  if (progress && progress.stage !== 'done' && progress.stage !== 'failed') {
    const percent = progress.total > 0 ? (progress.bytes / progress.total) * 100 : 0
    return (
      <div className="mt-2">
        <p className="mb-1 text-xs text-base-400">
          {progress.stage === 'downloading'
            ? `Downloading ${bytes(progress.bytes)}${progress.total > 0 ? ` of ${bytes(progress.total)}` : ''}`
            : progress.stage === 'extracting'
              ? 'Unpacking…'
              : 'Looking up the current version…'}
        </p>
        {percent > 0 && <ProgressBar value={percent} label="Downloading" />}
      </div>
    )
  }

  const error = progress?.error ?? requestError ?? (gone ? 'It was installed, but the file is gone. Antivirus may have removed it.' : undefined)
  return (
    <div className="mt-2 flex flex-wrap items-center gap-2">
      {onInstall ? (
        <button
          onClick={onInstall}
          disabled={pending}
          className="rounded-md bg-base-800 px-3 py-1 text-xs font-medium text-base-100 hover:bg-base-750 disabled:opacity-50 pointer-coarse:min-h-11"
        >
          {progress?.stage === 'failed' ? 'Try again' : update ? `Update to ${latest}` : 'Install'}
        </button>
      ) : (
        <span className="text-xs text-base-400">
          {update ? `${latest} is available` : present ? 'Installed' : 'Not installed'}
        </span>
      )}
      {error && <span className="min-w-0 text-xs break-words text-red-300">{error}</span>}
    </div>
  )
}
