import { useEffect, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link } from 'react-router-dom'
import { api, ApiError } from '../lib/api'
import { bytes, cx } from '../lib/format'
import { onWindows } from '../lib/install'
import { refreshLocalFiles, useAccess } from '../lib/queries'
import { toast } from '../lib/toast'
import { buttonClass } from '../lib/ui'
import { BrowseFolder } from './BrowseFolder'
import { ErrorState, Skeleton, Spinner, TextInput } from './ui'

interface LocalState {
  stats: { files: number; matched: number; unmatched: number; missing: number; bytes: number; anime: number }
  roots: string[] | null
  scanning: boolean
  titlesPending?: boolean
  lastScan?: { roots?: string[] | null; seen: number; video: number; took: string; errors?: string[] } | null
}

const small = buttonClass()
const UNREAD = ': not readable; its files were left as they were'
const NAMED = 3

function scanTrouble(scan: LocalState['lastScan']) {
  const roots = new Set<string>()
  const inside: string[] = []
  let unsaved = false
  for (const error of scan?.errors ?? []) {
    const root = scan?.roots?.find((r) => error.startsWith(`${r}: `))
    if (root) roots.add(root)
    else if (error.endsWith(UNREAD)) inside.push(error.slice(0, -UNREAD.length))
    else unsaved = true
  }
  return { roots, inside, unsaved }
}

export function LocalFolders() {
  const qc = useQueryClient()
  const access = useAccess().data
  const host = access?.host === true
  const local = useQuery({
    queryKey: ['local'],
    queryFn: () => api.get<LocalState>('/api/local'),
    refetchInterval: (q) => (q.state.data?.scanning ? 2000 : q.state.data?.titlesPending ? 10_000 : false),
  })
  const [path, setPath] = useState('')
  const save = useMutation({
    meta: { inline: true },
    mutationFn: (paths: string[]) => api.post<{ paths: string[] }>('/api/local/paths', { paths }),
    onSuccess: ({ paths }) => {
      qc.setQueryData<LocalState>(['local'], (now) => now && { ...now, roots: paths })
      refreshLocalFiles(qc)
      void qc.invalidateQueries({ queryKey: ['setup'] })
    },
  })
  const scan = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post('/api/local/scan'),
    onSuccess: async () => {
      await qc.refetchQueries({ queryKey: ['local'] })
      if (qc.getQueryData<LocalState>(['local'])?.scanning) return
      refreshLocalFiles(qc)
    },
  })
  const show = useMutation({
    meta: { inline: true },
    mutationFn: (folder: string) => api.post('/api/setup/show', { which: 'library', path: folder }),
  })

  const scanning = !!local.data?.scanning
  const titlesPending = !!local.data?.titlesPending
  const unsettled = scanning || titlesPending
  const wasUnsettled = useRef(unsettled)
  useEffect(() => {
    if (wasUnsettled.current && !unsettled) refreshLocalFiles(qc)
    wasUnsettled.current = unsettled
  }, [unsettled, qc])

  if (local.isPending) return <Skeleton className="my-3 h-24 w-full" />
  if (!local.data) return <ErrorState error={local.error} retry={() => void local.refetch()} />

  const roots = local.data.roots ?? []
  const stats = local.data.stats
  const trouble = scanTrouble(scanning ? null : local.data.lastScan)
  const problems =
    save.error instanceof ApiError ? ((save.error.body as { paths?: Record<string, string> } | undefined)?.paths ?? {}) : {}
  const remove = (folder: string) => {
    save.mutate(
      roots.filter((r) => r !== folder),
      {
        onSuccess: () =>
          toast(`Removed ${folder}`, 'info', {
            label: 'Undo',
            run: () => {
              const now = qc.getQueryData<LocalState>(['local'])?.roots ?? []
              if (now.includes(folder)) return
              save.mutateAsync([...now, folder]).catch((e: Error) => toast(`Couldn't put ${folder} back: ${e.message}`))
            },
          }),
      },
    )
  }
  const add = () => {
    const next = path.trim()
    if (!next) return
    const same = (a: string) => a.replace(/[\\/]+$/, '') === next.replace(/[\\/]+$/, '')
    if (roots.some(same)) {
      toast('That folder is already in the list', 'info')
      setPath('')
      return
    }
    save.mutate([...roots, next], { onSuccess: () => setPath('') })
  }

  return (
    <div className="py-1">
      {roots.length > 0 ? (
        <ul className="divide-y divide-white/5">
          {roots.map((folder, i) => (
            <li key={`${i} ${folder}`} className="flex flex-wrap items-center gap-x-3.5 gap-y-2 py-3">
              <span aria-hidden className="grid size-10 shrink-0 place-items-center rounded-full bg-accent-500/15 text-accent-300">
                <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinejoin="round">
                  <path d="M3.5 8A1.5 1.5 0 0 1 5 6.5h4l2 2h8A1.5 1.5 0 0 1 20.5 10v7.5A1.5 1.5 0 0 1 19 19H5a1.5 1.5 0 0 1-1.5-1.5z" />
                </svg>
              </span>
              <div className="min-w-0 flex-1 basis-48">
                <p className="truncate font-mono text-[13px] text-base-100" title={folder}>
                  {folder}
                </p>
                {trouble.roots.has(folder) && (
                  <p className="mt-0.5 text-xs text-amber-200">Can't be read right now. Its files were left as they were.</p>
                )}
              </div>
              {host && (
                <div className="flex shrink-0 gap-2 max-sm:pl-[3.375rem]">
                  <button type="button" onClick={() => show.mutate(folder)} disabled={show.isPending} aria-label={`Open ${folder}`} className={small}>
                    Open
                  </button>
                  <button type="button" onClick={() => remove(folder)} disabled={save.isPending} aria-label={`Remove ${folder}`} className={small}>
                    Remove
                  </button>
                </div>
              )}
            </li>
          ))}
        </ul>
      ) : (
        <p className="py-3 text-[13px] text-base-400">
          {access && !host
            ? 'Folders are added on the computer Yoru runs on.'
            : 'Add a folder of anime you already have. Yoru matches each file to its show and plays it straight from disk.'}
        </p>
      )}

      {host && (
        <form
          className="flex flex-wrap gap-2 border-t border-white/5 py-3"
          onSubmit={(e) => {
            e.preventDefault()
            add()
          }}
        >
          <TextInput
            value={path}
            onChange={(e) => {
              setPath(e.target.value)
              if (save.isError) save.reset()
            }}
            placeholder={onWindows ? 'Paste a folder, like D:\\Anime' : 'Paste a folder'}
            aria-label="Folder to add"
            className="min-w-0 flex-1 basis-56"
          />
          <BrowseFolder
            title="Add a folder of anime you already have"
            start={roots.at(-1)}
            disabled={save.isPending}
            onPick={(picked) => save.mutate([...roots, picked], { onSuccess: () => setPath('') })}
          />
          <button type="submit" disabled={save.isPending || path.trim() === ''} className={buttonClass('primary')}>
            {save.isPending && save.variables.length > roots.length ? 'Adding…' : 'Add folder'}
          </button>
        </form>
      )}
      {save.isError && (
        <div role="alert" className="pb-3 text-xs text-red-300">
          {Object.keys(problems).length > 0 ? (
            Object.entries(problems).map(([p, why]) => (
              <p key={p}>
                {p}: {why}
              </p>
            ))
          ) : (
            <p>{save.error.message}</p>
          )}
        </div>
      )}
      {show.isError && <p role="alert" className="pb-3 text-xs text-red-300">{show.error.message}</p>}

      {roots.length > 0 && stats && (
        <div className="flex flex-wrap items-center gap-x-4 gap-y-3 border-t border-white/5 py-3.5">
          <dl className="flex min-w-0 flex-1 flex-wrap gap-x-6 gap-y-2">
            <Stat label="Files" value={stats.files.toLocaleString()} />
            <Stat label="Shows" value={stats.anime.toLocaleString()} />
            <Stat label="Size" value={bytes(stats.bytes)} />
            {stats.unmatched > 0 && !titlesPending && <Stat label="Need a match" value={stats.unmatched.toLocaleString()} warn />}
          </dl>
          <div className="flex shrink-0 flex-wrap items-center gap-2">
            <Link to="/local" className={small}>
              {stats.unmatched > 0 && !titlesPending ? 'Match files' : 'See files'}
            </Link>
            {host && (
              <button type="button" onClick={() => scan.mutate()} disabled={scanning || scan.isPending} className={small}>
                {scanning && <Spinner className="size-3.5" />}
                {scanning ? 'Scanning…' : 'Scan again'}
              </button>
            )}
          </div>
        </div>
      )}
      {roots.length > 0 && titlesPending && (
        <p role="status" className="pb-3 text-xs text-base-400">
          Waiting for the title list. Your files are matched once it is here.
        </p>
      )}
      {roots.length > 0 && (trouble.inside.length > 0 || trouble.unsaved) && (
        <div className="space-y-1 pb-3 text-xs break-words text-amber-200">
          {trouble.inside.slice(0, NAMED).map((folder, i) => (
            <p key={`${i} ${folder}`}>{folder} can't be read right now. Its files were left as they were.</p>
          ))}
          {trouble.inside.length > NAMED && <p>And {trouble.inside.length - NAMED} more.</p>}
          {trouble.unsaved && <p>The last scan could not be saved. Scan again.</p>}
        </div>
      )}
      {scan.isError && <p role="alert" className="pb-3 text-xs text-red-300">{scan.error.message}</p>}
    </div>
  )
}

function Stat({ label, value, warn }: { label: string; value: string; warn?: boolean }) {
  return (
    <div className="flex flex-col">
      <dt className="text-xs text-base-400">{label}</dt>
      <dd className={cx('text-[15px] font-semibold tabular-nums', warn ? 'text-amber-200' : 'text-white')}>{value}</dd>
    </div>
  )
}
