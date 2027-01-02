import { useEffect, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '../lib/api'
import { useAccess } from '../lib/queries'
import { toast } from '../lib/toast'
import { Badge, Button, ErrorState, FilterToggle, Select, Skeleton, TextInput } from './ui'
import { iconButton as railButton } from './DownloadsBits'

export interface Site {
  type: string
  url: string
  adult: boolean
}

interface SitesState {
  sites: Array<Site & { problem?: string }>
  saved: boolean
  configPath: string
  kinds: string[]
}

const KIND_LABEL: Record<string, string> = { nyaa: 'Nyaa-style', tokyotosho: 'TokyoTosho' }

const iconButton = `${railButton} disabled:opacity-40 aria-disabled:opacity-40`

const idOf = (site: Site) => `${site.type} ${site.url} ${site.adult}`

export function SitesEditor() {
  const qc = useQueryClient()
  const sites = useQuery({ queryKey: ['sites'], queryFn: () => api.get<SitesState>('/api/sites') })
  const access = useAccess()
  const host = !!access.data?.host

  const save = useMutation({
    meta: { inline: true },
    mutationFn: (list: Site[]) => api.put<SitesState>('/api/sites', { sites: list }),
    onSuccess: (data) => {
      qc.setQueryData(['sites'], data)
      for (const key of ['setup', 'episodes', 'schedule', 'aired']) void qc.invalidateQueries({ queryKey: [key] })
    },
  })

  const shown = useRef<HTMLUListElement>(null)
  const moved = useRef('')
  const [said, setSaid] = useState('')
  useEffect(() => {
    if (!moved.current || save.isPending) return
    const row = [...(shown.current?.children ?? [])].find((el) => (el as HTMLElement).dataset.site === moved.current)
    moved.current = ''
    row?.querySelector<HTMLElement>('[data-up]')?.focus()
  }, [sites.data, save.isPending])

  if (sites.isPending) return <Skeleton className="h-24 w-full" />
  if (sites.isError && !sites.data) return <ErrorState error={sites.error} retry={() => void sites.refetch()} />

  const rows = sites.data.sites
  const usable = (from: typeof rows): Site[] => from.filter((s) => !s.problem).map(({ type, url, adult }) => ({ type, url, adult }))
  const list = usable(rows)
  const remove = (i: number) => {
    const gone = rows[i]
    save.mutate(usable(rows.filter((_, j) => j !== i)), {
      onSuccess: () =>
        toast(`Removed ${gone.url}`, 'info', {
          label: 'Undo',
          run: () => {
            const now = usable(qc.getQueryData<SitesState>(['sites'])?.sites ?? [])
            if (now.some((s) => idOf(s) === idOf(gone))) return
            const { type, url, adult } = gone
            save
              .mutateAsync([...now.slice(0, i), { type, url, adult }, ...now.slice(i)])
              .catch((e: Error) => toast(`Couldn't put ${url} back: ${e.message}`))
          },
        }),
    })
  }
  const raise = (i: number) => {
    if (i === 0) return
    moved.current = idOf(rows[i])
    save.mutate(usable([...rows.slice(0, i - 1), rows[i], rows[i - 1], ...rows.slice(i + 1)]), {
      onSuccess: () => setSaid(`${rows[i].url} is now number ${i}`),
    })
  }

  return (
    <div className="space-y-3 py-3">
      {rows.length === 0 ? (
        <p className="text-sm text-base-400">
          {access.data && !host
            ? 'No release sites yet. Add one on the computer Yoru runs on.'
            : 'Yoru ships with no torrent sites. Add one below: its feed type and address.'}
        </p>
      ) : (
        <ul ref={shown} className="space-y-2">
          {rows.map((site, i) => (
            <li key={`${i} ${idOf(site)}`} data-site={idOf(site)} className="flex flex-wrap items-center gap-2 rounded-lg bg-base-850/60 px-3 py-2">
              <div className="min-w-0 flex-1">
                <p className="truncate text-sm text-base-100" title={site.url}>
                  {site.url}
                </p>
                <p className="text-xs text-base-500">
                  {KIND_LABEL[site.type] ?? site.type}
                  {i === 0 && rows.length > 1 ? ' · first choice when several sites have the same release' : ''}
                </p>
                {site.problem && (
                  <p className="mt-0.5 text-xs text-red-300">{site.problem}. Left out when the list is next saved.</p>
                )}
              </div>
              {site.adult && <Badge tone="recap">Adult titles only</Badge>}
              {host && (
                <div className="flex shrink-0 items-center gap-1.5">
                  <button
                    data-up
                    onClick={() => raise(i)}
                    aria-disabled={i === 0}
                    disabled={save.isPending}
                    aria-label={`Move ${site.url} up`}
                    title="Move up"
                    className={iconButton}
                  >
                    ↑
                  </button>
                  <button
                    onClick={() => remove(i)}
                    disabled={save.isPending}
                    aria-label={`Remove ${site.url}`}
                    title="Remove"
                    className={iconButton}
                  >
                    ✕
                  </button>
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
      <p role="status" className="sr-only">
        {said}
      </p>

      {!sites.data.saved && rows.length > 0 && (
        <p className="text-xs text-base-500">
          From {sites.data.configPath || 'config.toml'}. A change here moves the list into Yoru, and config.toml's blocks are then ignored.
        </p>
      )}
      {save.isError && <p className="text-xs text-red-300">{save.error.message}</p>}

      {host ? (
        <AddSite
          kinds={sites.data.kinds}
          saving={save.isPending}
          adding={save.isPending && save.variables.length > list.length}
          onAdd={(site, added) => save.mutate([...list, site], { onSuccess: added })}
        />
      ) : (
        access.data && rows.length > 0 && <p className="text-xs text-base-500">Change sites from the computer Yoru runs on.</p>
      )}
    </div>
  )
}

function AddSite({
  kinds,
  saving,
  adding,
  onAdd,
}: {
  kinds: string[]
  saving: boolean
  adding: boolean
  onAdd: (site: Site, added: () => void) => void
}) {
  const [type, setType] = useState(kinds[0] ?? 'nyaa')
  const [url, setUrl] = useState('')
  const [adult, setAdult] = useState(false)
  const site: Site = { type, url: url.trim(), adult: adult && type === 'nyaa' }

  const test = useMutation({
    meta: { inline: true },
    mutationFn: (s: Site) => api.post<{ count: number; ms: number }>('/api/sites/test', s),
  })
  const asked = test.variables
  const tested = asked?.url === site.url && asked.type === site.type && asked.adult === site.adult
  const result = tested ? test.data : undefined
  const failed = tested && test.isError
  const answer = failed
    ? test.error.message
    : result && `${result.count} result${result.count === 1 ? '' : 's'} · ${(result.ms / 1000).toFixed(1)} s`

  return (
    <form
      className="flex flex-wrap items-center gap-2"
      onSubmit={(e) => {
        e.preventDefault()
        if (!site.url) return
        onAdd(site, () => {
          setUrl('')
          test.reset()
        })
      }}
    >
      <Select value={type} onChange={setType} aria-label="Feed type">
        {kinds.map((k) => (
          <option key={k} value={k}>
            {KIND_LABEL[k] ?? k}
          </option>
        ))}
      </Select>
      <TextInput
        value={url}
        onChange={(e) => setUrl(e.target.value)}
        placeholder="example.org"
        aria-label="Site address"
        inputMode="url"
        className="min-w-48 flex-1"
      />
      {type === 'nyaa' && (
        <FilterToggle on={adult} onChange={setAdult}>
          Adult titles only
        </FilterToggle>
      )}
      <Button onClick={() => test.mutate(site)} disabled={!site.url || test.isPending}>
        {test.isPending ? 'Testing…' : 'Test'}
      </Button>
      <Button type="submit" variant="primary" disabled={!site.url || saving}>
        {adding ? 'Adding…' : 'Add'}
      </Button>
      <div className={answer ? 'flex basis-full flex-wrap items-center gap-2 text-xs' : 'sr-only'}>
        <p role="status" className={failed ? 'text-red-300' : result?.count ? 'text-emerald-300' : 'text-amber-200'}>
          {answer}
        </p>
        {failed && (
          <Button type="button" size="sm" onClick={() => test.mutate(site)}>
            Try again
          </Button>
        )}
      </div>
    </form>
  )
}
