import { useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from 'react'
import { NavigationType, useLocation, useNavigate, useNavigationType, useSearchParams } from 'react-router-dom'
import { useMutation, useQuery } from '@tanstack/react-query'
import { api, ApiError, query, type DiscoverItem } from '../lib/api'
import { toCard } from '../lib/cards'
import { cx } from '../lib/format'
import { focusBeside, useDebounced, useMediaQuery } from '../lib/hooks'
import { useAlertsOff, useFilters, usePrefs, useSetPref } from '../lib/queries'
import { forgetAllSearches, forgetSearch, rememberSearch, useRecentSearches } from '../lib/recentSearches'
import { nextSeason } from '../lib/season'
import { openableLink, openLinkPath, openLinkWords } from '../lib/showLink'
import {
  choiceLabel,
  csv,
  FILTER_KEYS,
  FORMAT_LABELS,
  JAPANESE_ORDER,
  PER_PAGE,
  STATUS_LABELS,
  tagChoices,
  useBrowse,
  type FilterVocabulary,
} from '../components/browseQuery'
import { FilterMenu } from '../components/FilterMenu'
import { FilterSheet, SortSheet } from '../components/FilterSheet'
import { PosterCard, PosterGrid } from '../components/PosterCard'
import { SearchResults } from '../components/SearchResults'
import { RecentMenu } from '../components/SearchStart'
import { StudioFilter } from '../components/StudioFilter'
import { START_GROUPS, startGroup } from '../components/upcoming'
import { Button, Empty, ErrorState, Pager, RefreshFailed, Skeleton } from '../components/ui'

const SORT_LABELS: Record<string, string> = {
  popular: 'Most popular',
  trending: 'Trending',
  score: 'Highest rated',
  favourites: 'Most favourited',
  newest: 'Newest',
  oldest: 'Oldest',
  title: 'Title A to Z',
  episodes: 'Most episodes',
}

const WHOLE_CATALOGUE = 15_000

const asked = (text: string) => (text.trim().length >= 2 ? text : '')

export function Browse() {
  const cameBack = useNavigationType() === NavigationType.Pop
  const asksFocus = !!(useLocation().state as { focusSearch?: boolean } | null)?.focusSearch
  const focusSearch = asksFocus && !cameBack
  const [params, setParams] = useSearchParams()
  const [text, setText] = useState(params.get('q') ?? '')
  const debounced = useDebounced(text, 250)
  const wide = useMediaQuery('(min-width: 40rem)')
  const [sheet, setSheet] = useState<'filters' | 'sort' | null>(null)
  const [focused, setFocused] = useState(false)
  const form = useRef<HTMLFormElement>(null)
  const alertsOff = useAlertsOff()
  const recent = useRecentSearches()

  const filters = useFilters()
  const adult = usePrefs().data?.effective['home.adult_picks'] === 'true'
  const vocab = useMemo(() => {
    const all = filters.data as unknown as FilterVocabulary | undefined
    return all && !adult ? { ...all, genres: all.genres.filter((g) => g !== 'Hentai') } : all
  }, [filters.data, adult])
  const list = { loading: filters.isFetching, retry: () => void filters.refetch() }
  const sorts = vocab?.sorts ?? Object.keys(SORT_LABELS)
  const tags = tagChoices(vocab)
  const catalogue = useQuery({
    queryKey: ['corpus'],
    queryFn: ({ signal }) => api.get<{ anime: number }>('/api/corpus', signal),
    staleTime: (q) => ((q.state.data?.anime ?? 0) < WHOLE_CATALOGUE ? 60_000 : 6 * 60 * 60_000),
  })
  const held = catalogue.data?.anime ?? 0
  const placeholder = held >= 1000 ? `Search ${(Math.floor(held / 1000) * 1000).toLocaleString()} anime` : 'Search anime'

  const toTop = useCallback(() => {
    if (!wide) window.scrollTo(0, 0)
  }, [wide])

  const writeQuery = (value: string) => {
    const q = asked(value)
    const next = new URLSearchParams(params)
    if (q) next.set('q', q)
    else next.delete('q')
    if (next.get('q') !== params.get('q')) {
      next.delete('page')
      toTop()
    }
    if (next.toString() !== params.toString()) setParams(next, { replace: true })
  }

  const fromURL = params.get('q') ?? ''
  const [seen, setSeen] = useState(fromURL)
  if (fromURL !== seen) {
    setSeen(fromURL)
    if (fromURL !== asked(debounced) && fromURL !== asked(text)) setText(fromURL)
  }
  const first = useRef(true)
  const arrived = useEffectEvent((q: string) => {
    if (first.current || q !== asked(debounced)) rememberSearch(q)
    first.current = false
  })
  useEffect(() => arrived(fromURL), [fromURL])

  const writeLater = useEffectEvent((value: string) => {
    if (!openableLink(value)) writeQuery(value)
  })
  useEffect(() => writeLater(debounced), [debounced])

  const link = openableLink(text)
  const searching = asked(text) !== '' && !link
  const active = useMemo(() => Object.fromEntries(params.entries()), [params])
  const gridParams = useMemo(() => Object.fromEntries(Object.entries(active).filter(([k]) => k !== 'q')), [active])
  const { results, page, count: resultCount, capped, lastPage } = useBrowse(gridParams, !searching)

  const navigate = useNavigate()
  const narrowed = !!(active.tags || active.statuses || active.studio || active.season)
  const random = useMutation({
    meta: { inline: true },
    mutationFn: async () => {
      let shown = results.data?.items ?? []
      const fromShown = () => ({ id: shown[Math.floor(Math.random() * shown.length)].id })
      if (narrowed) {
        if (shown.length === 0) {
          const found = await api.get<{ items: DiscoverItem[] }>(
            `/api/browse${query({ ...gridParams, page: undefined, perPage: PER_PAGE })}`,
          )
          shown = found.items
        }
        if (shown.length === 0) throw new Error('Nothing matches these filters')
        return fromShown()
      }
      const formats = csv(active.formats)
      return api
        .get<{ id: number }>(
          `/api/random${query({
            genres: active.genres,
            format: formats.length ? formats[Math.floor(Math.random() * formats.length)] : undefined,
            year: active.year,
          })}`,
        )
        .catch((err: unknown) => {
          if (err instanceof ApiError && err.status === 404 && shown.length > 0) return fromShown()
          throw err
        })
    },
    onSuccess: (r) => navigate(`/anime/${r.id}`),
  })
  const openLink = (value: string) => navigate(openLinkPath(value))

  const set = (key: string, value?: string) => {
    const next = new URLSearchParams(params)
    if (value) next.set(key, value)
    else next.delete(key)
    next.delete('page')
    setParams(next)
    toTop()
  }

  const goToPage = useCallback(
    (n: number) => {
      const next = new URLSearchParams(params)
      next.set('page', String(n))
      setParams(next)
    },
    [params, setParams],
  )

  const clearFilters = useCallback(() => {
    const next = new URLSearchParams()
    if (active.q) next.set('q', active.q)
    if (active.sort) next.set('sort', active.sort)
    setParams(next)
    toTop()
  }, [active, setParams, toTop])

  const rememberShown = useCallback(() => rememberSearch(active.q ?? ''), [active])

  const shown = results.data?.items
  const cards = useMemo(() => shown?.map((anime) => <PosterCard key={anime.id} anime={toCard(anime)} />), [shown])

  const setStudio = (s?: { id: number; name: string }) => {
    const next = new URLSearchParams(params)
    if (s) {
      next.set('studio', String(s.id))
      next.set('studioName', s.name)
    } else {
      next.delete('studio')
      next.delete('studioName')
    }
    next.delete('page')
    setParams(next)
    toTop()
  }

  const applySheet = (draft: Record<string, string>) => {
    const next = new URLSearchParams()
    if (active.q) next.set('q', active.q)
    for (const [key, value] of Object.entries(draft)) if (value) next.set(key, value)
    setParams(next)
    setSheet(null)
    toTop()
  }

  const field = () => form.current?.querySelector('input')
  const [recentShut, setRecentShut] = useState(false)
  const showRecent = focused && !recentShut && !text && recent.length > 0
  const pickRecent = (search: string) => {
    setText(search)
    writeQuery(search)
    rememberSearch(search)
    settle()
  }
  const settle = () => {
    if (window.matchMedia('(pointer: coarse)').matches) field()?.blur()
    else field()?.focus()
  }
  const holdPlace = () => {
    if (form.current?.contains(document.activeElement)) field()?.focus()
  }
  const chipBox = useRef<HTMLDivElement>(null)
  const afterChips = () => {
    if (window.matchMedia('(pointer: coarse)').matches) return
    field()?.focus()
    setRecentShut(true)
  }
  const cancel = () => {
    setText('')
    writeQuery('')
    field()?.blur()
  }
  const clear = () => {
    setText('')
    writeQuery('')
    field()?.focus()
  }

  const without = (key: string, value: string) => () =>
    set(key, csv(active[key]).filter((x) => x !== value).join(','))
  const chips: Array<{ key: string; value: string; label: string; remove: () => void }> = [
    ...csv(active.genres).map((g) => ({ key: 'genres', value: g, label: g, remove: without('genres', g) })),
    ...csv(active.tags).map((t) => ({ key: 'tags', value: t, label: t, remove: without('tags', t) })),
    ...csv(active.formats).map((f) => ({ key: 'formats', value: f, label: choiceLabel(f, FORMAT_LABELS), remove: without('formats', f) })),
    ...csv(active.statuses).map((s) => ({ key: 'statuses', value: s, label: choiceLabel(s, STATUS_LABELS), remove: without('statuses', s) })),
    ...(active.studio
      ? [{ key: 'studio', value: active.studio, label: `Studio: ${active.studioName ?? active.studio}`, remove: () => setStudio() }]
      : []),
    ...(active.year ? [{ key: 'year', value: active.year, label: active.year, remove: () => set('year') }] : []),
    ...(active.season ? [{ key: 'season', value: active.season, label: choiceLabel(active.season), remove: () => set('season') }] : []),
  ]
  const filtered = FILTER_KEYS.some((k) => active[k])
  const coming = nextSeason()
  const comingSeason = active.season === coming.season && active.year === String(coming.year)

  const baseSort = searching ? 'Best match' : SORT_LABELS.popular
  const sortLabel = active.sort ? choiceLabel(active.sort, SORT_LABELS) : baseSort
  const countText =
    results.data && results.data.items.length > 0
      ? resultCount !== undefined
        ? `${resultCount.toLocaleString()}${capped ? '+' : ''} ${resultCount === 1 ? 'result' : 'results'}`
        : results.data.hasMore
          ? `${(page * PER_PAGE).toLocaleString()}+ results`
          : null
      : null

  const chipRow = (count: string | null) => (
    <div ref={chipBox} className={cx('flex items-center gap-2', wide ? 'flex-wrap' : 'no-scrollbar -mx-4 overflow-x-auto px-4 py-1')}>
      {chips.map((c) => (
        <button
          key={`${c.key}-${c.value}`}
          type="button"
          data-chip
          onClick={(e) => {
            focusBeside(e.currentTarget, '[data-chip]', chipBox.current, afterChips)
            c.remove()
          }}
          aria-label={`Remove ${c.label}`}
          className="tap relative flex h-9 shrink-0 items-center gap-1.5 rounded-poster bg-accent-500/15 pr-2 pl-3 text-[13px] font-medium whitespace-nowrap text-accent-300 transition-colors hover:bg-accent-500/25"
        >
          {c.label}
          <CrossGlyph />
        </button>
      ))}
      {(wide ? chips.length > 1 : chips.length > 0) && (
        <button
          type="button"
          onClick={(e) => {
            if (document.activeElement === e.currentTarget) afterChips()
            clearFilters()
          }}
          className="tap relative h-9 shrink-0 px-2 text-[13px] font-medium whitespace-nowrap text-base-400 transition-colors hover:text-white"
        >
          Clear filters
        </button>
      )}
      {count && (
        <span className={cx('shrink-0 text-[13px] whitespace-nowrap text-base-500 tabular-nums', wide && 'ml-auto')}>{count}</span>
      )}
    </div>
  )

  const showCancel = !wide && focused

  return (
    <div className="flex flex-col gap-4 sm:gap-5">
      <div className="flex items-center justify-between gap-3">
        <h1 className="page-title">Search</h1>
        <Button
          onClick={() => random.mutate()}
          disabled={random.isPending}
          title="A random anime that matches your filters"
        >
          <ShuffleIcon />
          {random.isPending ? 'Picking…' : 'Surprise me'}
        </Button>
      </div>

      <form
        ref={form}
        role="search"
        onSubmit={(e) => {
          e.preventDefault()
          if (link) return void openLink(text)
          writeQuery(text)
          rememberSearch(text)
          settle()
        }}
        onFocus={() => setFocused(true)}
        onBlur={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget)) setFocused(false)
        }}
        data-stuck="narrow"
        className="sticky top-[var(--bar,4rem)] z-30 -mx-4 -my-2 bg-base-950 px-4 py-2 transition-[top] duration-200 sm:static sm:m-0 sm:bg-transparent sm:p-0"
      >
        <div className="relative">
          <svg
            viewBox="0 0 24 24"
            aria-hidden
            className="pointer-events-none absolute top-1/2 left-3.5 size-[18px] -translate-y-1/2 text-base-500"
          >
            <circle cx="11" cy="11" r="6.5" fill="none" stroke="currentColor" strokeWidth="2" />
            <path d="m16 16 4.5 4.5" stroke="currentColor" strokeWidth="2" strokeLinecap="round" />
          </svg>
          <input
            id="yoru-page-search"
            type="search"
            autoFocus={focusSearch}
            value={text}
            onChange={(e) => {
              const value = e.target.value
              const pasted = (e.nativeEvent as InputEvent).inputType === 'insertFromPaste' || value.length - text.length > 1
              if (pasted && openableLink(value)) void openLink(value)
              else setText(value)
            }}
            onFocus={() => setRecentShut(false)}
            onClick={() => setRecentShut(false)}
            onKeyDown={(e) => {
              if (e.key === 'Escape' && showRecent) {
                e.preventDefault()
                setRecentShut(true)
              } else if (e.key === 'ArrowDown' && showRecent) {
                e.preventDefault()
                form.current?.querySelector<HTMLButtonElement>('[data-pick]')?.focus()
              }
            }}
            placeholder={placeholder}
            aria-label="Search"
            enterKeyHint="search"
            autoComplete="off"
            autoCorrect="off"
            autoCapitalize="none"
            spellCheck={false}
            className={cx(
              'h-12 w-full rounded-xl bg-base-800 pl-10 text-base text-base-100 transition-[box-shadow] placeholder:text-base-500 focus:ring-2 focus:ring-accent-300 focus:outline-hidden [&::-webkit-search-cancel-button]:hidden',
              showCancel ? 'pr-20' : text ? 'pr-12' : 'pr-3',
            )}
          />
          {showCancel ? (
            <button
              type="button"
              onMouseDown={(e) => e.preventDefault()}
              onClick={cancel}
              className="absolute inset-y-0 right-0 rounded-r-xl px-4 text-[15px] font-medium text-accent-300"
            >
              Cancel
            </button>
          ) : (
            text && (
              <button
                type="button"
                onClick={clear}
                aria-label="Clear search"
                title="Clear search"
                className="absolute inset-y-0 right-0 grid w-12 place-items-center rounded-r-xl text-base-500 transition-colors hover:text-white"
              >
                <CrossGlyph />
              </button>
            )
          )}
          {showRecent && !link && (
            <RecentMenu
              searches={recent}
              onPick={pickRecent}
              onForget={(search) => {
                holdPlace()
                forgetSearch(search)
              }}
              onForgetAll={() => {
                holdPlace()
                forgetAllSearches()
              }}
              onLeave={(shut) => {
                field()?.focus()
                setRecentShut(shut)
              }}
            />
          )}
        </div>
        {link && (
          <button
            type="submit"
            onMouseDown={(e) => e.preventDefault()}
            className="mt-2 flex min-h-11 w-full items-center gap-2 rounded-xl px-3 text-left text-sm font-medium text-accent-300 transition-colors hover:bg-base-800"
          >
            <span className="min-w-0 flex-1 truncate">{openLinkWords(link)}</span>
            <span aria-hidden className="text-base-500">
              ›
            </span>
          </button>
        )}
      </form>

      {text.trim().length === 1 && !link && (
        <p role="status" className="px-1 text-[13px] text-base-400">
          Type at least 2 letters to search.
        </p>
      )}

      {random.isError && (
        <p className="flex flex-wrap items-center gap-3 text-[13px] text-red-300">
          {random.error.message}
          <Button size="sm" onClick={() => random.mutate()}>
            Try again
          </Button>
        </p>
      )}

      {wide ? (
        <div className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <FilterMenu
              label="Genre"
              values={csv(active.genres)}
              options={vocab?.genres ?? []}
              list={list}
              onChange={(v) => set('genres', v.join(','))}
            />
            <FilterMenu
              label="Tags"
              values={csv(active.tags)}
              options={tags.all}
              featured={tags.popular}
              labels={tags.labels}
              list={list}
              onChange={(v) => set('tags', v.join(','))}
            />
            <FilterMenu
              label="Format"
              values={csv(active.formats)}
              options={vocab?.formats ?? []}
              labels={FORMAT_LABELS}
              list={list}
              onChange={(v) => set('formats', v.join(','))}
            />
            <FilterMenu
              label="Status"
              values={csv(active.statuses)}
              options={vocab?.statuses ?? []}
              labels={STATUS_LABELS}
              list={list}
              onChange={(v) => set('statuses', v.join(','))}
            />
            <StudioFilter
              value={active.studio ? { id: Number(active.studio), name: active.studioName ?? 'Studio' } : undefined}
              onChange={setStudio}
            />
            <FilterMenu
              label="Year"
              multiple={false}
              values={csv(active.year)}
              options={(vocab?.years ?? []).map(String)}
              list={list}
              onChange={(v) => set('year', v[0])}
            />
            <FilterMenu
              label="Season"
              multiple={false}
              values={csv(active.season)}
              options={vocab?.seasons ?? []}
              list={list}
              onChange={(v) => set('season', v[0])}
            />
          </div>
          {chips.length > 0 && chipRow(null)}
          <div className="flex min-h-9 items-center justify-between gap-3">
            {!searching && countText && <h2 className="text-[15px] font-semibold text-white tabular-nums">{countText}</h2>}
            <div className="ml-auto flex shrink-0 items-center gap-2">
              <span id="browse-sort" className="text-[13px] font-medium text-base-500">
                Sort
              </span>
              <FilterMenu
                describedBy="browse-sort"
                label={baseSort}
                base={baseSort}
                multiple={false}
                values={csv(active.sort).filter((s) => searching || s !== 'popular')}
                options={sorts.filter((s) => searching || s !== 'popular')}
                labels={SORT_LABELS}
                onChange={(v) => set('sort', v[0])}
              />
            </div>
          </div>
        </div>
      ) : (
        <>
          <div
            data-stuck="always"
            className={cx(
              'sticky z-20 -mx-4 flex gap-2 bg-base-950 px-4 py-2 transition-[top] duration-200',
              link ? 'top-[calc(var(--bar,4rem)+7.25rem)]' : 'top-[calc(var(--bar,4rem)+4rem)]',
            )}
          >
            <Button className="min-w-0 flex-1" onClick={() => setSheet('filters')} aria-haspopup="dialog">
              <FilterGlyph />
              <span className="tabular-nums">{chips.length > 0 ? `Filters · ${chips.length}` : 'Filters'}</span>
            </Button>
            <Button
              className="min-w-0 flex-1"
              onClick={() => setSheet('sort')}
              aria-haspopup="dialog"
              aria-label={`Sort: ${sortLabel}`}
            >
              <SortGlyph />
              <span className="truncate">{sortLabel}</span>
            </Button>
          </div>
          {chips.length > 0 && chipRow(searching ? null : countText)}
        </>
      )}

      {searching ? (
        <SearchResults
          params={active}
          filtered={filtered}
          onPage={goToPage}
          onOpen={rememberShown}
          onClearFilters={clearFilters}
        />
      ) : (
        <>
          {results.isError && results.data && <RefreshFailed retry={() => void results.refetch()} />}
          {results.data?.japaneseOrder && <p className="text-[13px] text-base-400">{JAPANESE_ORDER}</p>}
          {results.isError && !results.data ? (
            <ErrorState error={results.error} retry={() => results.refetch()} />
          ) : results.isPending ? (
            <div className="max-h-[calc(100dvh-14rem)] overflow-hidden">
              <PosterGrid>
                {Array.from({ length: 40 }, (_, i) => (
                  <div key={i}>
                    <Skeleton className="aspect-2/3 w-full" />
                    <Skeleton className="mt-2 h-4 w-3/4" />
                  </div>
                ))}
              </PosterGrid>
            </div>
          ) : results.data.items.length === 0 && page > 1 ? (
            <>
              <Empty title="Nothing more on this page" />
              <Pager page={page} hasMore={false} last={lastPage} onPage={goToPage} />
            </>
          ) : results.data.items.length === 0 ? (
            <Empty
              title="Nothing matched"
              hint={filtered ? 'Try removing a filter.' : undefined}
              action={filtered ? <Button onClick={clearFilters}>Clear filters</Button> : undefined}
            />
          ) : (
            <>
              {comingSeason || results.data.items.every((a) => a.status === 'NOT_YET_RELEASED') ? (
                <Upcoming items={results.data.items} alertsOff={alertsOff} />
              ) : (
                <PosterGrid>{cards}</PosterGrid>
              )}

              <Pager page={page} hasMore={results.data.hasMore} last={lastPage} onPage={goToPage} />
            </>
          )}
        </>
      )}

      {sheet === 'filters' && (
        <FilterSheet
          params={gridParams}
          q={searching ? active.q : undefined}
          vocab={vocab}
          list={list}
          onApply={applySheet}
          onClose={() => setSheet(null)}
        />
      )}
      {sheet === 'sort' && (
        <SortSheet
          value={active.sort}
          options={sorts}
          labels={SORT_LABELS}
          searching={searching}
          onChange={(v) => set('sort', v)}
          onClose={() => setSheet(null)}
        />
      )}
    </div>
  )
}

function Upcoming({ items, alertsOff }: { items: DiscoverItem[]; alertsOff: boolean }) {
  const setPref = useSetPref()
  const waiting = items.filter((a) => a.status === 'NOT_YET_RELEASED')
  const rest = items.filter((a) => a.status !== 'NOT_YET_RELEASED')
  return (
    <div className="space-y-8">
      {alertsOff && waiting.length > 0 && (
        <p className="surface flex flex-wrap items-center justify-between gap-2 px-4 py-2.5 text-sm text-base-300">
          Alerts are off for every show, so you can't set one here.
          <Button
            size="sm"
            onClick={() => setPref.mutate({ key: 'notify.enabled', value: 'true' })}
            disabled={setPref.isPending}
          >
            Turn alerts on
          </Button>
        </p>
      )}
      {START_GROUPS.map((group) => {
        const shows = waiting.filter((a) => startGroup(a) === group)
        if (shows.length === 0) return null
        return (
          <section key={group}>
            <h2 className="section-title mb-3">{group}</h2>
            <PosterGrid>
              {shows.map((anime) => (
                <PosterCard key={anime.id} anime={toCard(anime)} alert={!alertsOff} />
              ))}
            </PosterGrid>
          </section>
        )
      })}
      {rest.length > 0 && (
        <section>
          <h2 className="section-title mb-3">Already out or cancelled</h2>
          <PosterGrid>
            {rest.map((anime) => (
              <PosterCard key={anime.id} anime={toCard(anime)} />
            ))}
          </PosterGrid>
        </section>
      )}
    </div>
  )
}

function ShuffleIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path
        d="M4 7h3.5c1.4 0 2.6.7 3.4 1.8l2.2 3.4c.8 1.1 2 1.8 3.4 1.8H20M4 17h3.5c1.4 0 2.6-.7 3.4-1.8l2.2-3.4c.8-1.1 2-1.8 3.4-1.8H20M17 4l3 3-3 3M17 14l3 3-3 3"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function FilterGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0" aria-hidden>
      <path d="M4 6h16M7 12h10M10 18h4" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
    </svg>
  )
}

function SortGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0" aria-hidden>
      <path
        d="M7 4v16m0 0-3-3m3 3 3-3M17 20V4m0 0-3 3m3-3 3 3"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function CrossGlyph() {
  return (
    <svg viewBox="0 0 24 24" className="size-3.5 shrink-0 opacity-80" aria-hidden>
      <path d="m6 6 12 12M18 6 6 18" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" />
    </svg>
  )
}
