import { useRef } from 'react'
import type { useRestoreBackup } from '../lib/restore'
import { buttonClass } from '../lib/ui'
import { ConfirmInline } from './ui'

type Restoring = ReturnType<typeof useRestoreBackup>

export function RestorePicker({ backup, label, size }: { backup: Restoring; label: string; size?: 'lg' }) {
  const { picked, setPicked, restarting, restore } = backup
  const chooser = useRef<HTMLInputElement>(null)
  return (
    <>
      {picked ? (
        <div className="flex flex-wrap items-center gap-2">
          <ConfirmInline
            label={restore.isPending ? 'Restoring…' : 'Replace everything'}
            note={<span className="break-all">{picked.name}</span>}
            pending={restore.isPending}
            onConfirm={() => restore.mutate(picked)}
            onCancel={() => setPicked(null)}
          />
        </div>
      ) : (
        <button type="button" onClick={() => chooser.current?.click()} disabled={restarting} className={buttonClass('secondary', size)}>
          {label}
        </button>
      )}
      <input
        ref={chooser}
        type="file"
        accept=".db,application/vnd.sqlite3,application/octet-stream"
        className="hidden"
        onChange={(e) => {
          const file = e.target.files?.[0]
          e.target.value = ''
          if (file) {
            restore.reset()
            setPicked(file)
          }
        }}
      />
    </>
  )
}

export function RestoreNote({ backup }: { backup: Restoring }) {
  if (backup.restarting)
    return (
      <p role="status" className="text-xs text-base-300">
        Restarting Yoru to finish the restore…
      </p>
    )
  return backup.restore.isError && <p role="alert" className="text-xs text-red-300">{backup.restore.error.message}</p>
}
