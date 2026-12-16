import {
  createContext,
  Fragment,
  isValidElement,
  memo,
  useCallback,
  useContext,
  useDeferredValue,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Link, useSearchParams } from 'react-router-dom'
import { api, ApiError, withToken, type Tracker } from '../lib/api'
import { bytes, cx, relativeTime, speedLimit, WAITS, waitLabel, type SpeedUnit } from '../lib/format'
import { castImpossible } from '../player/cast'
import {
  refreshDownloads,
  refreshListState,
  useAccess,
  useHiddenShows,
  useAccessDevices,
  useDecideDevice,
  usePrefs,
  useSetPref,
  useSetup,
  useTrackers,
  type AccessDevice,
  type AccessState,
  type ApprovalMode,
  type GPUVideo,
} from '../lib/queries'
import { ANIME4K_MODES, ANIME4K_SIZES } from '../lib/anime4k'
import { RATE_NAMES, SMOOTH_RATES } from '../player/smooth'
import { ComponentState } from '../components/ComponentState'
import { ReleaseNotesList, type Notes } from '../components/ReleaseNotes'
import { SitesEditor } from '../components/SitesEditor'
import { WhereThingsGo } from '../components/WhereThingsGo'
import { LocalFolders } from '../components/LocalFolders'
import { ValueMenu } from '../components/ValueMenu'
import { AutoDeleteAsk } from '../components/AutoDeleteChoice'
import { useAutoDeleteChoice, useFocusBack } from '../lib/autoDelete'
import { useCustomValue } from '../components/CustomValue'
import { SHOW_SHORTCUTS } from '../components/keys'
import { install, INSTALL_HELP, useInstall } from '../lib/install'
import { asSubLook, previewStyle, SUB_LOOKS } from '../player/subLook'
import { SKIP_MODES, skipMode } from '../player/skipMode'
import { ON_MOBILE, QUALITIES, setDeviceQuality, setOnMobile, useNetwork, type OnMobile, type Quality } from '../player/network'
import { ENCODERS } from '../player/encoders'
import { SEEN_KEY, useNewSettings } from '../lib/whatsNew'
import { asTheme, previewAccent, THEMES } from '../lib/theme'
import { parseHex } from '../lib/colour'
import { ColourPicker } from '../components/ColourPicker'
import { PopSheet } from '../components/PopSheet'
import { HOME_ROWS, hiddenRows } from '../lib/homeRows'
import { ReleasePicker } from '../components/ReleasePicker'
import { desktopNotifyWanted } from '../lib/notifications'
import { pushState, setDeviceAlerts, testPush, type PushState } from '../lib/push'
import {
  Button,
  ConfirmInline,
  ErrorState,
  inputClass,
  PageHeader,
  ProgressBar,
  SaveHint,
  SearchInput,
  Segmented,
  Skeleton,
  Switch as UiSwitch,
  TextInput,
} from '../components/ui'
import { buttonClass, ControlLabel } from '../lib/ui'
import { useDebounced, useHeldData, useMediaQuery } from '../lib/hooks'
import { copyText, PACES } from '../lib/downloads'
import { useAvatarEdit, useProfile } from '../lib/profile'
import { NameChoice } from '../components/NameChoice'
import { SECRET, secretClass } from '../lib/secret'
import { updateMoving, updatePercent, useRestartToUpdate, useUpdateActions, useUpdateStatus } from '../lib/update'
import { UpdateRestartDialog } from '../components/UpdateButton'
import { Avatar } from '../components/YouBits'
import { AvatarEditor } from '../components/AvatarEditor'

const TABS = [
  { id: 'New', label: 'New', summary: '', tile: '' },
  { id: 'Playback', label: 'Playback', summary: 'Auto next, skipping, player', tile: 'bg-[#5865f2]' },
  { id: 'Language', label: 'Language and display', summary: 'Audio, subtitles, titles, Home rows', tile: 'bg-[#2b8fbf]' },
  { id: 'Sound', label: 'Sound and picture', summary: 'Voice boost, night mode, Anime4K, smooth motion', tile: 'bg-[#c0623a]' },
  { id: 'Accounts', label: 'Accounts', summary: 'AniList, MyAnimeList, Discord', tile: 'bg-[#3c9a6b]' },
  { id: 'Library', label: 'Library', summary: 'Local files, backup', tile: 'bg-[#8a6bd0]' },
  { id: 'Notifications', label: 'Notifications', summary: 'New episode alerts', tile: 'bg-[#c9a23a]' },
  { id: 'Downloads', label: 'Downloads', summary: 'Sites, quality, auto-download, speed', tile: 'bg-[#2f7d5b]' },
  { id: 'Storage', label: 'Storage', summary: 'Space, cache, folders', tile: 'bg-[#4b7fa8]' },
  { id: 'Devices', label: 'Devices', summary: 'Phones, TVs, pairing, install', tile: 'bg-[#5d6475]' },
  { id: 'Computer', label: 'This computer', summary: 'Window, startup, sleep', tile: 'bg-[#5d6475]' },
  { id: 'About', label: 'About', summary: 'Version, updates, log', tile: 'bg-[#3b4152]' },
] as const
type Tab = (typeof TABS)[number]['id']
type Category = Exclude<Tab, 'New'>
type CategoryInfo = Extract<(typeof TABS)[number], { id: Category }>
const CATEGORIES = TABS.filter((t): t is CategoryInfo => t.id !== 'New')
const CATEGORY = Object.fromEntries(CATEGORIES.map((t) => [t.id, t])) as Record<Category, CategoryInfo>
const GROUPS: ReadonlyArray<{ title: string; tabs: readonly Category[] }> = [
  { title: 'Watching', tabs: ['Playback', 'Language', 'Sound'] },
  { title: 'You', tabs: ['Accounts', 'Library', 'Notifications'] },
  { title: 'This PC', tabs: ['Downloads', 'Storage', 'Devices', 'Computer', 'About'] },
]
const RENAMED: Record<string, Tab> = { Quality: 'Downloads', Trackers: 'Accounts', Access: 'Devices', Jobs: 'About' }
const isTab = (v: string | null): v is Tab => TABS.some((t) => t.id === v)
const NEW_TITLE = 'New since your update'

export function Settings() {
  const [params, setParams] = useSearchParams()
  const wide = useMediaQuery('(min-width: 40rem)')
  const connected = params.get('connected')
  const wanted = params.get('tab')
  const renamed = wanted ? RENAMED[wanted] : undefined
  const fresh = useNewSettings()
  const news = fresh.rows.length + fresh.changes.length
  const hasNew = news > 0
  const asked: Tab | undefined = isTab(wanted) ? wanted : (renamed ?? (connected ? 'Accounts' : undefined))
  const tab: Tab = asked && (asked !== 'New' || hasNew) ? asked : 'Playback'
  const [text, setText] = useState(params.get('q') ?? '')
  const typed = useDebounced(text, 300)
  useEffect(() => {
    const next = new URLSearchParams(params)
    if (typed) next.set('q', typed)
    else next.delete('q')
    if (next.toString() !== params.toString()) setParams(next, { replace: true })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [typed])
  const fromURL = params.get('q') ?? ''
  useEffect(() => {
    if (fromURL !== typed) setText(fromURL)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fromURL])
  const query = text.trim().toLowerCase()
  const shownQuery = useDeferredValue(query)
  const setTab = (t: Tab) => {
    const next = new URLSearchParams(params)
    next.set('tab', t)
    next.delete('q')
    setText('')
    setParams(next, { replace: window.matchMedia('(min-width: 40rem)').matches })
  }
  const handlers = useRef({ setTab, clear: () => setText('') })
  useLayoutEffect(() => {
    handlers.current = { setTab, clear: () => setText('') }
  })
  const openTab = useCallback((t: Tab) => handlers.current.setTab(t), [])
  const clearSearch = useCallback(() => handlers.current.clear(), [])

  const view = wide ? 'wide' : query ? 'search' : asked ? tab : 'list'
  useEffect(() => {
    if (view !== 'wide') window.scrollTo(0, 0)
  }, [view])

  const search = (
    <SearchInput
      value={text}
      onChange={(e) => setText(e.target.value)}
      onClear={() => setText('')}
      placeholder="Search settings"
      aria-label="Search settings"
      className="w-full"
    />
  )

  const banner = connected && (
    <div className="animate-fade-in flex items-center justify-between gap-4 rounded-lg border border-accent-500/40 bg-accent-500/10 px-3 py-2">
      <p className="text-sm text-accent-200">Connected to {connected === 'mal' ? 'MyAnimeList' : 'AniList'}.</p>
      <button
        onClick={() => setParams({ tab }, { replace: true })}
        aria-label="Dismiss"
        className="tap relative rounded px-2 text-accent-300/70 hover:text-accent-100"
      >
        ✕
      </button>
    </div>
  )

  if (!wide && asked && !query) {
    return (
      <div className="space-y-4">
        <h1 className="page-title">{tab === 'New' ? NEW_TITLE : CATEGORY[tab].label}</h1>
        {banner}
        <div className="animate-fade-in">
          <TabBody tab={tab} />
        </div>
      </div>
    )
  }

  if (!wide) {
    return (
      <div className="space-y-3">
        <h1 className="page-title">Settings</h1>
        {banner}
        {search}
        {query ? (
          <SearchResults query={shownQuery || query} onOpen={openTab} onClear={clearSearch} />
        ) : (
          <CategoryList news={hasNew ? news : 0} unseen={fresh.unseen} />
        )}
      </div>
    )
  }

  return (
    <div className="mx-auto w-full max-w-[63rem] space-y-5">
      <PageHeader title="Settings" />
      {banner}
      <div className="flex gap-6 lg:gap-8">
        <SideTabs tab={query ? undefined : tab} news={hasNew ? news : 0} unseen={fresh.unseen} search={search} onChange={setTab} />
        <div className="animate-fade-in w-full max-w-[47rem] min-w-0">
          {query ? <SearchResults query={shownQuery || query} onOpen={openTab} onClear={clearSearch} /> : <TabBody tab={tab} />}
        </div>
      </div>
    </div>
  )
}

function TabBody({ tab }: { tab: Tab }) {
  switch (tab) {
    case 'New':
      return <NewSettings />
    case 'Playback':
      return <PlaybackTab />
    case 'Language':
      return <LanguageTab />
    case 'Computer':
      return <ComputerTab />
    case 'Sound':
      return <SoundTab />
    case 'Downloads':
      return <DownloadsTab />
    case 'Storage':
      return <StorageTab />
    case 'Accounts':
      return <AccountsTab />
    case 'Library':
      return <LibraryTab />
    case 'Notifications':
      return <NotificationsTab />
    case 'Devices':
      return <DevicesTab />
    case 'About':
      return <AboutTab />
  }
}

const SearchQuery = createContext('')
const OnlyRows = createContext<Set<string> | null>(null)
const SectionMatched = createContext(false)

function matches(query: string, ...texts: Array<string | undefined>) {
  const words = texts.filter(Boolean).join(' ').toLowerCase()
  return query.split(/\s+/).every((w) => words.includes(w))
}

const SearchResults = memo(function SearchResults({
  query,
  onOpen,
  onClear,
}: {
  query: string
  onOpen: (t: Tab) => void
  onClear: () => void
}) {
  return (
    <SearchQuery value={query}>
      <div className="animate-fade-in space-y-6 [&:not(:has([data-shown])):not(:has([data-loading]))>[data-empty]]:block">
        {CATEGORIES.map((t) => (
          <div key={t.id} className="space-y-3 [&:not(:has([data-shown]))]:hidden">
            <button
              onClick={() => onOpen(t.id)}
              className="flex min-h-11 items-center gap-2.5 rounded-lg text-[15px] font-semibold text-base-100 transition-colors hover:text-white focus:outline-hidden focus-visible:ring-2 focus-visible:ring-accent-400 sm:text-sm"
            >
              <Tile tab={t.id} small />
              {t.label} ›
            </button>
            <SectionMatched value={matches(query, t.label)}>
              <TabBody tab={t.id} />
            </SectionMatched>
          </div>
        ))}
        <div data-empty className="surface hidden p-6 text-center">
          <p className="text-sm text-base-300">No setting matches “{query}”.</p>
          <button onClick={onClear} className={cx(buttonClass(), 'mt-3')}>
            Clear search
          </button>
        </div>
      </div>
    </SearchQuery>
  )
})

function NewMark({ news, unseen }: { news: number; unseen: boolean }) {
  return (
    <>
      <span className="min-w-0 flex-1 py-1">
        {NEW_TITLE} · {news}
      </span>
      {unseen && <span role="img" aria-label="not seen yet" className="size-2 shrink-0 rounded-full bg-accent-400" />}
    </>
  )
}

function CategoryList({ news, unseen }: { news: number; unseen: boolean }) {
  const row =
    'flex min-h-14 items-center gap-3 px-4 py-2 transition-colors active:bg-base-850 focus:outline-hidden focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset'
  return (
    <nav aria-label="Settings sections" className="flex flex-col gap-3">
      {news > 0 && (
        <ul className="overflow-hidden surface">
          <li>
            <Link to="?tab=New" className={cx(row, 'text-[15px] font-medium text-accent-300')}>
              <NewMark news={news} unseen={unseen} />
              <Chevron />
            </Link>
          </li>
        </ul>
      )}
      {GROUPS.map((g) => (
        <Fragment key={g.title}>
          <h2 className="px-1 pt-1 text-[13px] font-semibold text-base-400">{g.title}</h2>
          <ul className="divide-y divide-white/5 overflow-hidden surface">
            {g.tabs.map((id) => (
              <li key={id}>
                <Link to={`?tab=${id}`} className={row}>
                  <Tile tab={id} />
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-[15px] font-medium text-base-100">{CATEGORY[id].label}</span>
                    <span className="block truncate text-[13px] text-base-400">{CATEGORY[id].summary}</span>
                  </span>
                  <Chevron />
                </Link>
              </li>
            ))}
          </ul>
        </Fragment>
      ))}
    </nav>
  )
}

function SideTabs({
  tab,
  news,
  unseen,
  search,
  onChange,
}: {
  tab?: Tab
  news: number
  unseen: boolean
  search: ReactNode
  onChange: (t: Tab) => void
}) {
  const ids = useId()
  const base =
    'flex min-h-10 w-full items-center gap-2.5 rounded-lg px-2.5 text-left text-sm transition-colors pointer-coarse:min-h-11 focus:outline-hidden focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset'
  const item = (selected: boolean) =>
    cx(base, selected ? 'bg-base-800 font-semibold text-base-100' : 'text-base-400 hover:bg-base-900 hover:text-base-100')
  return (
    <nav
      aria-label="Settings sections"
      className="sticky top-20 -m-1 flex max-h-[calc(100dvh-6rem)] w-[13.5rem] shrink-0 flex-col gap-1 self-start overflow-y-auto p-1 pb-3 no-scrollbar lg:w-[14.5rem]"
    >
      {search}
      {news > 0 && (
        <div className="mt-2">
          <button
            aria-current={tab === 'New' ? 'page' : undefined}
            onClick={() => onChange('New')}
            className={cx(base, 'font-semibold text-accent-300', tab === 'New' ? 'bg-base-800' : 'hover:bg-base-900')}
          >
            <NewMark news={news} unseen={unseen} />
          </button>
        </div>
      )}
      {GROUPS.map((g, i) => (
        <div key={g.title}>
          <p id={`${ids}-${i}`} className="px-2.5 pt-4 pb-1 text-[13px] font-semibold text-base-400">
            {g.title}
          </p>
          <div role="group" aria-labelledby={`${ids}-${i}`} className="flex flex-col gap-0.5">
            {g.tabs.map((id) => (
              <button key={id} aria-current={id === tab ? 'page' : undefined} onClick={() => onChange(id)} className={item(id === tab)}>
                <Tile tab={id} small />
                {CATEGORY[id].label}
              </button>
            ))}
          </div>
        </div>
      ))}
    </nav>
  )
}

function NewSettings() {
  const fresh = useNewSettings()
  const setPref = useSetPref()
  const rows = useMemo(() => new Set(fresh.rows.map((r) => r.label)), [fresh.rows])
  return (
    <div className="space-y-6">
      <Section title={`Since ${fresh.from}`} hint="New and changed in the updates since the version you had. Tweak them here or in their own tabs.">
        {fresh.changes.map((c) => (
          <div key={c.what} data-row className="py-3">
            <p className="text-[15px] font-medium text-base-100 sm:text-sm">{c.what}</p>
            <p className="mt-0.5 text-[13px] leading-snug text-base-400 sm:text-xs">
              Before: {c.before} · Now: {c.now}
            </p>
          </div>
        ))}
        <div data-row className="flex min-h-14 items-center py-3">
          <Button size="sm" disabled={!fresh.unseen} onClick={() => setPref.mutate({ key: SEEN_KEY, value: fresh.current })}>
            {fresh.unseen ? 'Seen them' : 'Seen'}
          </Button>
        </div>
      </Section>
      <OnlyRows value={rows}>
        {CATEGORIES.map((t) => (
          <div key={t.id} className="space-y-3 [&:not(:has([data-shown]))]:hidden">
            <p className="flex items-center gap-2.5 text-[15px] font-semibold text-base-100 sm:text-sm">
              <Tile tab={t.id} small />
              {t.label}
            </p>
            <TabBody tab={t.id} />
          </div>
        ))}
      </OnlyRows>
    </div>
  )
}

const TAB_ICONS: Record<Category, ReactNode> = {
  Playback: <path d="M8 5.5v13l11-6.5-11-6.5Z" fill="currentColor" stroke="none" />,
  Language: (
    <>
      <rect x="3" y="5" width="18" height="14" rx="3" />
      <path d="M7 14h4M13 14h4M7 10.5h10" strokeLinecap="round" />
    </>
  ),
  Sound: <path d="M4 10v4h4l5 4V6L8 10H4ZM16.5 9a4 4 0 0 1 0 6" strokeLinejoin="round" strokeLinecap="round" />,
  Accounts: (
    <>
      <circle cx="12" cy="8.5" r="3.8" />
      <path d="M5 20c0-3.6 3.1-6 7-6s7 2.4 7 6" strokeLinecap="round" />
    </>
  ),
  Library: <path d="M5 4h4v16H5zM10.5 4h4v16h-4zM16 5.5l3.6-1 3 14.6-3.6.9z" strokeLinejoin="round" />,
  Notifications: <path d="M6 16V11a6 6 0 0 1 12 0v5l1.5 2h-15L6 16ZM10 20.5a2 2 0 0 0 4 0" strokeLinejoin="round" />,
  Downloads: <path d="M12 4v11m0 0 4-4m-4 4-4-4M5 19h14" strokeLinecap="round" strokeLinejoin="round" />,
  Storage: (
    <>
      <ellipse cx="12" cy="6.5" rx="7" ry="2.5" />
      <path d="M5 6.5v11c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5v-11M5 12c0 1.4 3.1 2.5 7 2.5s7-1.1 7-2.5" />
    </>
  ),
  Devices: (
    <>
      <rect x="7" y="3" width="10" height="18" rx="2" />
      <path d="M11 17.5h2" strokeLinecap="round" />
    </>
  ),
  Computer: (
    <>
      <rect x="3" y="4" width="18" height="12" rx="2" />
      <path d="M8 20h8M12 16v4" strokeLinecap="round" />
    </>
  ),
  About: (
    <>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 11v5M12 8h.01" strokeWidth="2.2" strokeLinecap="round" />
    </>
  ),
}

function Tile({ tab, small }: { tab: Category; small?: boolean }) {
  return (
    <span
      aria-hidden
      className={cx('grid shrink-0 place-items-center text-white', CATEGORY[tab].tile, small ? 'size-6 rounded-md' : 'size-7 rounded-lg')}
    >
      <svg viewBox="0 0 24 24" className={small ? 'size-3.5' : 'size-4'} fill="none" stroke="currentColor" strokeWidth="1.9">
        {TAB_ICONS[tab]}
      </svg>
    </span>
  )
}

function Chevron() {
  return (
    <svg viewBox="0 0 24 24" className="size-4 shrink-0 text-base-500" aria-hidden>
      <path d="m9.5 6 6 6-6 6" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function Section({ title, hint, keywords, children }: { title: string; hint?: string; keywords?: string; children: ReactNode }) {
  const query = useContext(SearchQuery)
  const tabMatched = useContext(SectionMatched)
  const only = useContext(OnlyRows)
  const all = only ? false : !query || tabMatched || matches(query, title, hint, keywords)
  return (
    <section data-shown={query && all ? '' : undefined} className={cx('space-y-2', !all && '[&:not(:has([data-shown]))]:hidden')}>
      <h2 className="px-1 text-[13px] font-semibold text-base-400">{title}</h2>
      <div className={cx('divide-y divide-white/5 surface px-4', !all && '[&>:not([data-row])]:hidden')}>
        <SectionMatched value={all}>{children}</SectionMatched>
      </div>
      {hint && <p className="px-1 text-[13px] leading-snug text-base-500 sm:text-xs sm:leading-relaxed">{hint}</p>}
    </section>
  )
}

function useShownBySearch(...words: string[]) {
  const query = useContext(SearchQuery)
  const sectionMatched = useContext(SectionMatched)
  return !query || sectionMatched || matches(query, ...words)
}

const RowLabel = ControlLabel
const ROW_CONTROLS = 'a, button, input, select, textarea, label, [role="switch"], [role="combobox"], [tabindex]'

function Row({
  label,
  hint,
  keywords,
  stacked,
  under,
  below,
  children,
}: {
  label: string
  hint?: string
  keywords?: string
  stacked?: boolean
  under?: boolean
  below?: ReactNode
  children: ReactNode
}) {
  const query = useContext(SearchQuery)
  const all = useContext(SectionMatched)
  const only = useContext(OnlyRows)
  const shown = only ? only.has(label) : !query || all || matches(query, label, hint, keywords)
  const compact = !stacked && isValidElement(children) && (children.type === Switch || children.type === ValueMenu)
  const tap = (e: React.MouseEvent<HTMLDivElement>) => {
    const hit = (e.target as Element).closest(ROW_CONTROLS)
    if ((hit && e.currentTarget.contains(hit)) || window.getSelection()?.toString()) return
    e.currentTarget.querySelector<HTMLElement>('[data-control] [role="switch"], [data-control] [role="combobox"]')?.click()
  }
  return (
    <div
      data-row
      data-under={under && shown ? '' : undefined}
      data-shown={(query || only) && shown ? '' : undefined}
      hidden={!shown}
      onClick={compact ? tap : undefined}
      className={cx(
        'flex min-h-14 gap-x-4 gap-y-2 py-3',
        stacked ? 'flex-col justify-center' : 'items-center justify-between',
        !stacked && (!compact || !!below) && 'flex-wrap',
        'has-[+[data-under]]:border-b-0',
        under && 'pt-1',
        compact && 'cursor-pointer',
      )}
    >
      <div className={cx('min-w-0', !stacked && 'flex-1', !stacked && !compact && 'basis-48')}>
        <p className="text-[15px] font-medium text-base-100 sm:text-sm">
          {label}
          {only && <span className="ml-2 rounded bg-accent-500/20 px-1.5 py-0.5 text-xs font-medium text-accent-200">New</span>}
        </p>
        {hint && <p className="mt-0.5 text-[13px] leading-snug text-base-400 sm:text-xs sm:leading-relaxed">{hint}</p>}
      </div>
      <div data-control className={cx('flex', compact ? 'max-w-[50%] shrink-0' : 'max-w-full', !stacked && 'justify-end')}>
        <RowLabel value={label}>{children}</RowLabel>
      </div>
      {below && <div className="basis-full">{below}</div>}
    </div>
  )
}

function Switch({
  on,
  onChange,
  label,
  disabled,
}: {
  on: boolean
  onChange: (v: boolean) => void
  label?: string
  disabled?: boolean
}) {
  return <UiSwitch on={on} onChange={onChange} disabled={disabled} aria-label={label} />
}

function useFlag() {
  const prefs = usePrefs()
  const setPref = useSetPref()
  const values = prefs.data?.effective ?? {}
  return {
    loading: prefs.isPending,
    failed: prefs.isError && !prefs.data ? <ErrorState error={prefs.error} retry={() => void prefs.refetch()} /> : null,
    get: (key: string) => values[key] === 'true',
    value: (key: string) => values[key] ?? '',
    range: (key: string) => prefs.data?.ranges?.[key],
    set: (key: string, value: string, done?: () => void) =>
      setPref.mutate({ key, value }, done ? { onSettled: done } : undefined),
  }
}

interface AppStartup {
  on: boolean
  tray: boolean
  awakeProblem?: string
}

function useStartup(enabled = true) {
  return useQuery({ queryKey: ['app-startup'], queryFn: () => api.get<AppStartup>('/api/app/startup'), enabled })
}

function WindowSection({ f }: { f: ReturnType<typeof useFlag> }) {
  const access = useAccess()
  const awakeProblem = useStartup(!!access.data?.host).data?.awakeProblem
  if (access.isPending) return null
  if (!access.data?.host) {
    return (
      <Section title="This computer" hint="How Yoru runs on the computer it's installed on." keywords="window startup awake">
        <p className="py-3 text-sm text-base-400">These are set on the computer Yoru runs on, in its own window.</p>
      </Section>
    )
  }
  return (
    <Section title="This computer" hint="How Yoru runs on the computer it's installed on.">
      <Row label="Open Yoru" hint="From the next start. F11 switches either way." keywords="window fullscreen maximized">
        <ValueMenu
          value={f.value('window.mode') || 'fullscreen'}
          onChange={(v) => f.set('window.mode', v)}
          options={[
            { value: 'fullscreen', label: 'Fullscreen' },
            { value: 'maximized', label: 'Maximized' },
          ]}
        />
      </Row>
      <CloseWindowRow f={f} />
      <SignInRow />
      <Row
        label="Stay awake while another device watches"
        hint={
          f.get('power.awake_watching')
            ? awakeProblem
              ? `This computer can't be kept awake: ${awakeProblem}`
              : 'A phone, TV or cast keeps this computer awake while it plays. The screen still turns off.'
            : 'This computer sleeps on its own schedule, even mid-episode on another device.'
        }
        keywords="sleep awake power standby phone tv cast"
      >
        <Switch on={f.get('power.awake_watching')} onChange={(v) => f.set('power.awake_watching', String(v))} />
      </Row>
      <Row
        label="Stay awake while downloading"
        hint={
          f.get('power.awake_downloading')
            ? awakeProblem
              ? `This computer can't be kept awake: ${awakeProblem}`
              : 'This computer stays awake until downloads finish.'
            : 'Downloads stop while this computer sleeps and carry on when it wakes.'
        }
        keywords="sleep awake power standby downloads overnight"
      >
        <Switch on={f.get('power.awake_downloading')} onChange={(v) => f.set('power.awake_downloading', String(v))} />
      </Row>
    </Section>
  )
}

function SignInRow() {
  const qc = useQueryClient()
  const startup = useStartup()
  const set = useMutation({
    meta: { inline: true },
    mutationFn: (on: boolean) => api.post<AppStartup>('/api/app/startup', { on }),
    onSuccess: (data) => qc.setQueryData(['app-startup'], data),
  })
  const on = startup.data?.on ?? false
  const where = startup.data?.tray === false ? 'in the background' : 'in the tray'
  const hint = startup.isError
    ? (startup.error as Error).message
    : set.isError
      ? (set.error as Error).message
      : on
        ? 'Downloads, alerts and your other devices work without opening it.'
        : 'Yoru starts when you open it.'
  return (
    <Row label={`Start Yoru when I sign in, ${where}`} hint={hint} keywords="startup sign in login boot autostart tray">
      <Switch on={on} onChange={(v) => set.mutate(v)} disabled={set.isPending || startup.isPending} />
    </Row>
  )
}

function CloseWindowRow({ f }: { f: ReturnType<typeof useFlag> }) {
  const startup = useStartup()
  if (startup.data?.tray !== true) return null
  const tray = f.value('window.on_close') === 'tray'
  return (
    <Row
      label="When the window closes"
      hint={
        tray
          ? 'Downloads and your other devices keep going; the tray icon opens or exits Yoru.'
          : 'Downloads and your other devices stop with it.'
      }
      keywords="close exit quit tray background minimize"
    >
      <ValueMenu
        value={tray ? 'tray' : 'exit'}
        onChange={(v) => f.set('window.on_close', v)}
        options={[
          { value: 'exit', label: 'Exit Yoru' },
          { value: 'tray', label: 'Keep running in the tray' },
        ]}
      />
    </Row>
  )
}

function CastingSection({ f }: { f: ReturnType<typeof useFlag> }) {
  if (castImpossible()) return null
  return (
    <Section
      title="Casting"
      hint="To a Chromecast or Google TV, from the Cast button in the player's bar."
      keywords="chromecast google tv cast"
    >
      <Row
        label="Draw subtitles into the picture"
        hint={
          f.get('cast.burn_subtitles')
            ? 'The TV shows them as here, signs included. Needs the episode downloaded.'
            : 'The TV shows plain text, without fonts and signs.'
        }
        keywords="burn burned subtitles signs fonts"
      >
        <Switch on={f.get('cast.burn_subtitles')} onChange={(v) => f.set('cast.burn_subtitles', String(v))} />
      </Row>
    </Section>
  )
}

function VLCNote() {
  const f = useFlag()
  const setup = useSetup()
  if (f.value('playback.player') !== 'vlc' || !setup.data || setup.data.vlc) return null
  return (
    <p className="py-3 text-xs text-red-300">
      VLC was not found. Install it from{' '}
      <a href="https://www.videolan.org/vlc/" target="_blank" rel="noreferrer" className="underline hover:text-white">
        videolan.org
      </a>
      , or if it is installed somewhere unusual set{' '}
      <code>vlc_path</code> in {setup.data.configPath} to its folder, then restart Yoru.
    </p>
  )
}

function PlaybackTab() {
  const f = useFlag()
  if (f.loading) return <Skeleton className="h-64 w-full" />
  if (f.failed) return f.failed

  return (
    <div className="space-y-4">
      <Section title="Automatic" hint="Flipping one in the player changes it here too.">
        <Row label="Auto play" hint="Starts as soon as the page opens." keywords="autoplay">
          <Switch on={f.get('playback.autoplay')} onChange={(v) => f.set('playback.autoplay', String(v))} />
        </Row>
        <Row label="Auto next episode" hint="Counts down at the end, then plays the next." keywords="autonext countdown">
          <Switch on={f.get('playback.autonext')} onChange={(v) => f.set('playback.autonext', String(v))} />
        </Row>
        <Row
          label="Ask if still watching"
          hint={
            f.get('playback.autonext')
              ? 'After this many episodes untouched, Auto next stops and asks.'
              : 'Needs Auto next episode.'
          }
          keywords="still watching asleep sleep binge pause"
          under
        >
          <ValueMenu
            value={f.value('playback.still_watching') || '3'}
            onChange={(v) => f.set('playback.still_watching', v)}
            options={[
              { value: '0', label: 'Never' },
              { value: '2', label: 'After 2 episodes' },
              { value: '3', label: 'After 3 episodes' },
              { value: '5', label: 'After 5 episodes' },
            ]}
          />
        </Row>
        <Row label="Ask for a score" hint="After the last episode of a season or film." keywords="rate rating score stars review prompt">
          <Switch on={f.get('playback.ask_score')} onChange={(v) => f.set('playback.ask_score', String(v))} />
        </Row>
        <Row
          label="Skip filler and recap episodes"
          hint="Next and download ahead step over them."
        >
          <Switch on={f.get('playback.skip_filler')} onChange={(v) => f.set('playback.skip_filler', String(v))} />
        </Row>
        <Row
          label="Counts as watched at"
          hint={
            f.value('sync.progress_at') === 'ed'
              ? 'When the ending song starts, or at 90% if that is unknown.'
              : 'How far in an episode is ticked and synced to your tracker.'
          }
          keywords="watched threshold progress percent credits ending"
        >
          <ValueMenu
            value={f.value('sync.progress_at') || '0.9'}
            onChange={(v) => f.set('sync.progress_at', v)}
            options={[
              { value: '0.8', label: '80%' },
              { value: '0.85', label: '85%' },
              { value: '0.9', label: '90%' },
              { value: '0.95', label: '95%' },
              { value: 'ed', label: 'When the ending starts' },
            ]}
          />
        </Row>
      </Section>

      <SkippingSection f={f} />

      <Section title="Player">
        <Row label="Default player" hint="mpv and VLC play on this computer only; phones and TVs use the browser." keywords="mpv vlc external">
          <ValueMenu
            value={f.value('playback.player')}
            onChange={(v) => f.set('playback.player', v)}
            options={[
              { value: 'browser', label: 'In browser' },
              { value: 'mpv', label: 'mpv' },
              { value: 'vlc', label: 'VLC' },
            ]}
          />
        </Row>
        <VLCNote />
        <Row
          label="Keyboard shortcuts"
          hint="Change the player's keys on this device."
          keywords="keys hotkeys keyboard accessibility screen reader"
        >
          <Button size="sm" onClick={() => window.dispatchEvent(new Event(SHOW_SHORTCUTS))}>
            Change keys
          </Button>
        </Row>
      </Section>

      <CastingSection f={f} />
    </div>
  )
}

function LanguageTab() {
  const f = useFlag()
  if (f.loading) return <Skeleton className="h-64 w-full" />
  if (f.failed) return f.failed

  return (
    <div className="space-y-4">
      <Section title="Audio and subtitles">
        <Row label="Audio preference" keywords="sub dub dubbed subbed language">
          <ValueMenu
            value={f.value('audio.prefer')}
            onChange={(v) => f.set('audio.prefer', v)}
            options={[
              { value: 'sub', label: 'Subbed' },
              { value: 'dub', label: 'Dubbed' },
              { value: 'either', label: 'Either' },
            ]}
          />
        </Row>
        <SubtitleLanguages f={f} />
        <SubtitlesWithDub f={f} />
        <JimakuKey />
      </Section>

      <Section title="Subtitle style">
        <Row
          label="Subtitle look"
          hint="Dialogue only; signs and songs stay as made."
          keywords="subs captions style colour color outline box yellow readable"
          below={
            <span
              aria-hidden
              className="grid h-9 w-36 place-items-center rounded bg-[linear-gradient(135deg,#384868,#6e5546)] text-xs font-semibold"
            >
              <span style={previewStyle(asSubLook(f.value('subtitle.look')))}>Where to next?</span>
            </span>
          }
        >
          <ValueMenu value={f.value('subtitle.look')} onChange={(v) => f.set('subtitle.look', v)} options={SUB_LOOKS} />
        </Row>
        <Row
          label="Raise subtitles"
          hint="Moves dialogue clear of text in the picture. Not when casting."
          keywords="subs position height margin higher"
        >
          <Switch on={f.get('subtitle.raise')} onChange={(v) => f.set('subtitle.raise', String(v))} />
        </Row>
      </Section>

      <Section title="Display">
        <ThemeRows f={f} />
        <Row label="Show titles as" keywords="english romaji names">
          <ValueMenu
            value={f.value('display.titles')}
            onChange={(v) => f.set('display.titles', v)}
            options={[
              { value: 'english', label: 'English' },
              { value: 'romaji', label: 'Romaji' },
            ]}
          />
        </Row>
        <Row
          label="Hide spoilers"
          hint="Blurs unwatched episodes and hides their titles. Tap the eye to see one."
          keywords="spoilers blur hide titles synopsis thumbnails"
        >
          <ValueMenu
            value={f.value('display.spoilers') || 'after_next'}
            onChange={(v) => f.set('display.spoilers', v)}
            options={[
              { value: 'after_next', label: 'After the next episode' },
              { value: 'unwatched', label: 'Every unwatched episode' },
              { value: 'off', label: 'Off' },
            ]}
          />
        </Row>
      </Section>

      <Section title="Home">
        <HomeRowsRow f={f} />
        <Row
          label="Adult titles"
          hint="Off hides 18+ shows that aren't on your list."
          keywords="adult 18+ nsfw hentai recommendations schedule recent"
        >
          <Switch on={f.get('home.adult_picks')} onChange={(v) => f.set('home.adult_picks', String(v))} />
        </Row>
        <NotInterestedRow />
      </Section>
    </div>
  )
}

function NotInterestedRow() {
  const qc = useQueryClient()
  const hidden = useHiddenShows()
  const show = useMutation({
    meta: { inline: true },
    mutationFn: (animeId: number) => api.post('/api/bookmarks', { animeId, hidden: false }),
    onSettled: () => {
      void qc.invalidateQueries({ queryKey: ['hidden'] })
      void qc.invalidateQueries({ queryKey: ['home'] })
    },
  })
  const [all, setAll] = useState(false)
  const items = hidden.data?.items ?? []
  const shown = all ? items : items.slice(0, HIDDEN_FIRST)
  return (
    <Row
      label="Not interested"
      hint={
        items.length > 0
          ? `${items.length} ${items.length === 1 ? 'show' : 'shows'} hidden from For you and Sequels.`
          : 'Shows you hide from For you and Sequels are listed here.'
      }
      keywords="not interested hidden recommendations for you sequels dismissed"
      stacked={items.length > 0}
    >
      {items.length > 0 ? (
        <div className="w-full">
          <ul aria-label="Hidden shows" className="divide-y divide-base-800/70">
            {shown.map((h) => {
              const title = h.title || `Show ${h.animeId}`
              return (
                <li key={h.animeId} className="flex min-h-14 items-center gap-3 py-1.5">
                  <Link to={`/anime/${h.animeId}`} className="flex min-w-0 flex-1 items-center gap-3 rounded-lg text-base-100 transition-colors hover:text-white">
                    {h.cover ? (
                      <img src={h.cover} alt="" loading="lazy" decoding="async" className="aspect-2/3 w-8 shrink-0 rounded-md object-cover" />
                    ) : (
                      <span aria-hidden className="aspect-2/3 w-8 shrink-0 rounded-md bg-base-800" />
                    )}
                    <span className="min-w-0 truncate text-[15px] sm:text-sm">{title}</span>
                  </Link>
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => show.mutate(h.animeId)}
                    disabled={show.isPending && show.variables === h.animeId}
                    aria-label={`Show ${title} again`}
                  >
                    {show.isPending && show.variables === h.animeId ? 'Showing…' : 'Show again'}
                  </Button>
                </li>
              )
            })}
          </ul>
          {items.length > HIDDEN_FIRST && (
            <Button variant="ghost" size="sm" className="mt-1 -ml-3" onClick={() => setAll(!all)} aria-expanded={all}>
              {all ? 'Show fewer' : `Show all ${items.length}`}
            </Button>
          )}
        </div>
      ) : null}
    </Row>
  )
}

const HIDDEN_FIRST = 5

function HomeRowsRow({ f }: { f: ReturnType<typeof useFlag> }) {
  const hidden = hiddenRows(f.value('home.hidden'))
  const set = (id: string, on: boolean) => {
    if (on) hidden.delete(id)
    else hidden.add(id)
    f.set('home.hidden', JSON.stringify(HOME_ROWS.map((r) => r.id).filter((r) => hidden.has(r))))
  }
  return (
    <Row
      label="Rows on Home"
      hint="On every device. Reorder them with Edit Home, at the end of Home."
      keywords="home rows rails hide collapse for you sequels trending season upcoming"
      stacked
    >
      <div className="grid w-full gap-x-8 sm:grid-cols-2">
        {HOME_ROWS.map((row) => (
          <div key={row.id} className="flex items-center justify-between gap-3 py-1.5">
            <span className="text-sm text-base-300">{row.label}</span>
            <Switch label={row.label} on={!hidden.has(row.id)} onChange={(on) => set(row.id, on)} />
          </div>
        ))}
      </div>
    </Row>
  )
}

function ComputerTab() {
  const f = useFlag()
  if (f.loading) return <Skeleton className="h-64 w-full" />
  if (f.failed) return f.failed
  return <WindowSection f={f} />
}

function SoundTab() {
  const f = useFlag()
  if (f.loading) return <Skeleton className="h-64 w-full" />
  if (f.failed) return f.failed

  return (
    <div className="space-y-4">
      <Section title="Sound" hint="Browser player only; also in the player's sound menu.">
        <Row label="Voice boost" hint="Lifts dialogue over music and effects. Press V in the player." keywords="dialogue speech clear">
          <ValueMenu
            value={f.value('playback.voice') || 'off'}
            onChange={(v) => f.set('playback.voice', v)}
            options={[
              { value: 'off', label: 'Off' },
              { value: 'medium', label: 'Medium (+6 dB)' },
              { value: 'high', label: 'High (+12 dB)' },
            ]}
          />
        </Row>
        <Row label="Night mode" hint="Evens out loud effects and quiet lines." keywords="compress dynamic range">
          <Switch on={f.get('playback.night')} onChange={(v) => f.set('playback.night', String(v))} />
        </Row>
        <Row label="Headphones" hint="Eases hard-panned sound, as speakers in a room do." keywords="crossfeed">
          <Switch on={f.get('playback.headphones')} onChange={(v) => f.set('playback.headphones', String(v))} />
        </Row>
        <Row label="Mono" hint="Both channels in both ears, for voices mixed to one side.">
          <Switch on={f.get('playback.mono')} onChange={(v) => f.set('playback.mono', String(v))} />
        </Row>
        <Row label="Volume boost" hint="Raises a quiet release, limited so nothing clips." keywords="louder gain">
          <ValueMenu
            value={f.value('playback.boost') || 'off'}
            onChange={(v) => f.set('playback.boost', v)}
            options={[
              { value: 'off', label: 'Off' },
              { value: 'medium', label: 'Medium (twice as loud)' },
              { value: 'high', label: 'High (four times)' },
            ]}
          />
        </Row>
      </Section>

      <Section title="Anime4K" keywords="upscale sharpen">
        <Row
          label="Anime4K upscaling"
          hint="Sharpens the picture. Needs mpv or a browser with WebGPU; phones keep it off unless turned on there."
          keywords="upscale sharpen"
        >
          <Switch on={f.get('playback.anime4k')} onChange={(v) => f.set('playback.anime4k', String(v))} />
        </Row>
        <Row
          label="Mode"
          hint={ANIME4K_MODES.find((m) => m.id === f.value('playback.anime4k_mode'))?.hint}
          keywords="anime4k upscale"
        >
          <ValueMenu
            value={f.value('playback.anime4k_mode')}
            onChange={(v) => f.set('playback.anime4k_mode', v)}
            options={ANIME4K_MODES.map((m) => ({ value: m.id, label: m.title }))}
          />
        </Row>
        <Row
          label="Size in mpv"
          hint={`mpv only; each step up roughly doubles GPU cost. ${
            ANIME4K_SIZES.find((s) => s.id === f.value('playback.anime4k_size'))?.hint ?? ''
          }`}
          keywords="anime4k upscale gpu"
        >
          <ValueMenu
            value={f.value('playback.anime4k_size')}
            onChange={(v) => f.set('playback.anime4k_size', v)}
            options={ANIME4K_SIZES.map((s) => ({ value: s.id, label: s.id }))}
          />
        </Row>
      </Section>

      <GraphicsCardSection f={f} />

      <Section
        title="Smooth motion"
        hint="Browser player only."
        keywords="frame generation interpolation fps flyhigh 60fps"
      >
        <Row
          label="Smooth motion"
          hint="Adds frames for smoother motion. Phones stay off unless turned on there."
          keywords="frame generation interpolation fps flyhigh 60fps"
        >
          <Switch on={f.get('playback.smooth')} onChange={(v) => f.set('playback.smooth', String(v))} />
        </Row>
        <Row
          label="Frame rate"
          hint="Even steps of each episode's frame rate, at most 120 fps."
          keywords="smooth motion frame generation fps"
        >
          <ValueMenu
            value={f.value('playback.smooth_rate') || 'auto'}
            onChange={(v) => f.set('playback.smooth_rate', v)}
            options={SMOOTH_RATES.map((r) => ({ value: r, label: RATE_NAMES[r] }))}
          />
        </Row>
        <Row
          label="Smooth held drawings"
          hint="Smooths characters too, not just the camera. Fast moves can look blurry."
          keywords="smooth motion frame generation cadence twos"
        >
          <Switch on={f.get('playback.smooth_held')} onChange={(v) => f.set('playback.smooth_held', String(v))} />
        </Row>
      </Section>

      <Section title="Picture">
        <Row
          label="Soften flashing"
          hint="Dims sudden bright flashes, on every device and in mpv. Not a guarantee against photosensitive epilepsy. Episodes are converted while it's on."
          keywords="photosensitive epilepsy seizure flash strobe"
        >
          <Switch on={f.get('playback.soften_flashing')} onChange={(v) => f.set('playback.soften_flashing', String(v))} />
        </Row>
        <Row
          label="Hardware decoding"
          hint="mpv only. Decodes on the graphics card where mpv knows it works; off if the picture glitches."
          keywords="hwdec gpu"
        >
          <Switch on={f.get('playback.mpv_hwdec')} onChange={(v) => f.set('playback.mpv_hwdec', String(v))} />
        </Row>
        <Row label="Smooth banding" hint="mpv only. Evens out stepped gradients in skies and shadows." keywords="deband">
          <Switch on={f.get('playback.mpv_deband')} onChange={(v) => f.set('playback.mpv_deband', String(v))} />
        </Row>
      </Section>
    </div>
  )
}

function upscaleHint(gpu: GPUVideo): string {
  if (gpu.upscale === 'nvidia' && gpu.upscaleOff)
    return 'Super resolution is off in the NVIDIA App: turn it on under System, Video.'
  if (gpu.upscale === 'nvidia') return 'Sharpens with RTX Video, in place of Anime4K in mpv.'
  if (gpu.upscale === 'intel') return "Sharpens with Intel's video upscaling, in place of Anime4K in mpv."
  if (gpu.vlc) return 'VLC only with this graphics card.'
  return 'Needs an NVIDIA RTX, Intel Arc or AMD graphics card.'
}

function hdrHint(gpu: GPUVideo): string {
  if (!gpu.rtx) return 'Needs an NVIDIA RTX graphics card.'
  if (!gpu.hdr) return 'Turn on HDR in Windows first: press Win + Alt + B.'
  if (gpu.hdrOff) return 'RTX Video HDR is off in the NVIDIA App: turn it on under System, Video.'
  return 'Brighter highlights and richer colour with RTX Video HDR.'
}

function GraphicsCardSection({ f }: { f: ReturnType<typeof useFlag> }) {
  const gpu = useSetup().data?.gpuVideo
  if (!gpu) return null
  return (
    <Section title="Graphics card" hint="mpv and VLC only." keywords="nvidia rtx intel arc amd driver">
      <Row label="Graphics card upscaling" hint={upscaleHint(gpu)} keywords="rtx video super resolution vsr upscale sharpen">
        <Switch on={f.get('playback.gpu_upscale')} onChange={(v) => f.set('playback.gpu_upscale', String(v))} />
      </Row>
      <Row label="Convert to HDR" hint={hdrHint(gpu)} keywords="rtx video hdr truehdr sdr brightness">
        <Switch on={f.get('playback.gpu_hdr')} onChange={(v) => f.set('playback.gpu_hdr', String(v))} />
      </Row>
    </Section>
  )
}

function DiscordSection({ f }: { f: ReturnType<typeof useFlag> }) {
  const access = useAccess()
  if (!access.data?.host) return null
  const on = f.get('discord.enabled')
  return (
    <Section title="Discord">
      <Row
        label="Show what I'm watching"
        hint="Your profile shows the show, episode and time left. Needs the Discord desktop app here; adult titles never show."
        keywords="rich presence status"
      >
        <Switch on={on} onChange={(v) => f.set('discord.enabled', String(v))} />
      </Row>
      {on && (
        <Row label="Include other devices" hint="Also what plays on a phone or TV through this Yoru." under>
          <Switch on={f.get('discord.everywhere')} onChange={(v) => f.set('discord.everywhere', String(v))} />
        </Row>
      )}
    </Section>
  )
}

const LANGUAGES = [
  { code: 'en', name: 'English' },
  { code: 'es', name: 'Spanish' },
  { code: 'pt', name: 'Portuguese' },
  { code: 'fr', name: 'French' },
  { code: 'de', name: 'German' },
  { code: 'it', name: 'Italian' },
  { code: 'ru', name: 'Russian' },
  { code: 'ar', name: 'Arabic' },
  { code: 'zh', name: 'Chinese' },
  { code: 'ko', name: 'Korean' },
  { code: 'id', name: 'Indonesian' },
  { code: 'vi', name: 'Vietnamese' },
  { code: 'th', name: 'Thai' },
]

const RAINBOW = 'conic-gradient(#f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00)'

function ThemeRows({ f }: { f: ReturnType<typeof useFlag> }) {
  const theme = asTheme(f.value('display.theme'))
  const mono = theme === 'mono'
  const saved = parseHex(f.value('display.accent'))
  const [draft, setDraft] = useState<string | null>(null)
  const timer = useRef<number | undefined>(undefined)
  const pending = useRef<string | null>(null)
  const flush = useRef(() => {})
  const accent = draft ?? saved ?? THEMES[0].accent

  const commit = (hex: string) => {
    window.clearTimeout(timer.current)
    pending.current = null
    f.set('display.accent', hex)
  }
  useEffect(() => {
    if (!pending.current) setDraft(null)
  }, [saved])
  useEffect(() => {
    flush.current = () => {
      if (pending.current) commit(pending.current)
    }
  })
  useEffect(() => () => flush.current(), [])
  const pick = (hex: string, final: boolean) => {
    setDraft(hex)
    previewAccent(hex)
    window.clearTimeout(timer.current)
    if (final) return commit(hex)
    pending.current = hex
    timer.current = window.setTimeout(() => commit(hex), 400)
  }
  const choose = (id: string) => {
    if (id === 'custom' && !saved) f.set('display.accent', THEMES.find((t) => t.id === theme)?.accent ?? THEMES[0].accent)
    f.set('display.theme', id)
  }
  const [open, setOpen] = useState(false)
  const anchor = useRef<HTMLDivElement>(null)
  const close = () => {
    setOpen(false)
    flush.current()
  }
  const custom = theme === 'custom'
  const [wasCustom, setWasCustom] = useState(custom)
  if (wasCustom !== custom) {
    setWasCustom(custom)
    if (!custom) setOpen(false)
  }
  const tile = (selected: boolean) =>
    cx(
      'relative flex min-h-13 cursor-pointer items-center gap-3 rounded-xl border px-3 py-2 transition-colors has-focus-visible:ring-2 has-focus-visible:ring-white',
      selected ? 'border-accent-400 bg-accent-500/10' : 'border-base-750 hover:border-base-600',
    )
  const option = (id: string, name: string, dot: string, extra?: string) => (
    <label
      className={cx(tile(id === theme), extra)}
      onClick={id === 'custom' ? (e) => e.detail > 0 && setOpen(true) : undefined}
    >
      <input type="radio" name="theme" value={id} checked={id === theme} onChange={() => choose(id)} className="sr-only" />
      <span aria-hidden className="size-6 shrink-0 rounded-full" style={{ background: dot }} />
      <span className="min-w-0 text-sm font-medium text-base-100">{name}</span>
    </label>
  )

  return (
    <>
      <Row label="Theme" keywords="colour color accent appearance look dark blurple violet moon sakura tide black white custom picker hex" stacked>
        <div role="radiogroup" aria-label="Theme" className="grid w-full grid-cols-2 gap-2 sm:grid-cols-3">
          {THEMES.map((t) => option(t.id, t.name, t.accent))}
          <div ref={anchor} className="relative col-span-full">
            {option('custom', 'Custom colour', custom ? 'var(--color-accent-500)' : (saved ?? RAINBOW), custom ? 'pr-24 sm:pr-40' : undefined)}
            {custom && (
              <button
                type="button"
                aria-haspopup="dialog"
                aria-expanded={open}
                onClick={() => setOpen(true)}
                className="absolute inset-y-1 right-1 flex items-center gap-2 rounded-lg px-3 text-sm font-semibold text-accent-300 outline-hidden transition-colors hover:bg-white/5 focus-visible:ring-2 focus-visible:ring-white"
              >
                <span className="hidden font-medium text-base-400 tabular-nums sm:inline">{accent.toUpperCase()}</span>
                Change
              </button>
            )}
          </div>
        </div>
        <PopSheet open={open && custom} onClose={close} title="Custom colour" anchor={anchor} width={344} need={412}>
          <div className="p-2 pb-3 sm:p-2.5">
            <ColourPicker
              value={accent}
              onChange={pick}
              action={
                <Button variant="primary" onClick={close}>
                  Done
                </Button>
              }
            />
          </div>
        </PopSheet>
      </Row>
      <Row
        label="Pure black background"
        hint={mono ? 'Black and white always has it.' : 'Saves power on OLED screens.'}
        keywords="oled amoled dark"
      >
        <Switch on={mono || f.get('display.black')} disabled={mono} onChange={(v) => f.set('display.black', String(v))} />
      </Row>
    </>
  )
}

function SubtitleLanguages({ f }: { f: ReturnType<typeof useFlag> }) {
  const chosen: string[] = (() => {
    try {
      const parsed = JSON.parse(f.value('subtitle.languages') || '["en"]')
      return Array.isArray(parsed) ? parsed : ['en']
    } catch {
      return ['en']
    }
  })()

  const set = (next: string[]) => f.set('subtitle.languages', JSON.stringify(next))
  const toggle = (code: string) =>
    set(chosen.includes(code) ? chosen.filter((c) => c !== code) : [...chosen, code])

  return (
    <Row
      label="Subtitle languages"
      hint={
        chosen.length === 0
          ? "None chosen: language doesn't affect which release is picked."
          : 'In order, best first.'
      }
      keywords="subs captions"
      stacked
    >
      <div className="flex flex-wrap gap-1.5">
        {LANGUAGES.map((lang) => {
          const at = chosen.indexOf(lang.code)
          return (
            <button
              key={lang.code}
              aria-pressed={at >= 0}
              onClick={() => toggle(lang.code)}
              className={cx(
                'rounded-md px-2.5 py-1.5 text-xs font-medium transition-colors',
                at >= 0
                  ? 'bg-accent-500/20 text-accent-300 ring-1 ring-accent-500/40'
                  : 'bg-base-850 text-base-400 hover:bg-base-800 hover:text-base-200',
              )}
            >
              {at >= 0 && <span className="mr-1 tabular-nums opacity-70">{at + 1}</span>}
              {lang.name}
            </button>
          )
        })}
      </div>
    </Row>
  )
}

function JimakuKey() {
  const qc = useQueryClient()
  const host = useAccess().data?.host !== false
  const state = useQuery({ queryKey: ['jimaku'], queryFn: () => api.get<{ set: boolean }>('/api/jimaku') })
  const [key, setKey] = useState('')
  const [removing, setRemoving] = useState(false)
  const save = useMutation({
    meta: { inline: true },
    mutationFn: (value: string) => api.post<{ set: boolean }>('/api/jimaku/key', { key: value }),
    onSuccess: (res) => {
      qc.setQueryData(['jimaku'], res)
      setKey('')
    },
  })
  const set = state.data?.set
  if (!host) {
    return (
      <Row
        label="Jimaku (Japanese subtitles)"
        hint={set ? "Set on the PC. Jimaku's files show in the player's subtitles menu." : 'Add a Jimaku key on the PC.'}
        keywords="japanese subtitles jimaku learning immersion api key"
      >
        <></>
      </Row>
    )
  }
  return (
    <Row
      label="Jimaku (Japanese subtitles)"
      hint={
        save.isError
          ? (save.error as Error).message
          : set
            ? "Saved. Jimaku's files show in the player's subtitles menu."
            : 'Paste an API key from jimaku.cc for Japanese subtitles in the player.'
      }
      keywords="japanese subtitles jimaku learning immersion api key"
    >
      <div className="flex flex-wrap justify-end gap-2">
        {set && removing ? (
          <ConfirmInline
            label="Remove key"
            onConfirm={() => save.mutate('', { onSettled: () => setRemoving(false) })}
            onCancel={() => setRemoving(false)}
            pending={save.isPending}
            size="sm"
          />
        ) : set ? (
          <Button size="sm" onClick={() => setRemoving(true)}>
            Remove key
          </Button>
        ) : (
          <>
            <TextInput
              {...SECRET}
              aria-label="Jimaku API key"
              placeholder="API key"
              value={key}
              onChange={(e) => setKey(e.target.value)}
              className={cx('w-48', secretClass)}
            />
            <Button size="sm" onClick={() => save.mutate(key)} disabled={!key.trim() || save.isPending}>
              {save.isPending ? 'Checking…' : 'Save'}
            </Button>
          </>
        )}
      </div>
    </Row>
  )
}

function SubtitlesWithDub({ f }: { f: ReturnType<typeof useFlag> }) {
  return (
    <Row
      label="Subtitles with a dub"
      hint="When the dub is in one of your subtitle languages."
      keywords="dub signs songs forced captions"
    >
      <ValueMenu
        value={f.value('subtitle.with_dub') || 'signs'}
        onChange={(v) => f.set('subtitle.with_dub', v)}
        options={[
          { value: 'signs', label: 'Signs and songs only' },
          { value: 'off', label: 'Off' },
          { value: 'same', label: 'Same as with sub' },
        ]}
      />
    </Row>
  )
}

interface OrphanResult {
  files: { name: string; bytes: number }[]
  removed: number
  freedBytes: number
  kept?: string[]
}

function StorageTab() {
  const f = useFlag()
  const qc = useQueryClient()
  const [confirmPurge, setConfirmPurge] = useState(false)
  const deleteChoice = useAutoDeleteChoice(f.value('cache.autodelete') || 'off', (v) => f.set('cache.autodelete', v))
  const deleteSpot = useFocusBack(!!deleteChoice.asking)
  const cache = useQuery({ queryKey: ['cache'], queryFn: () => api.get<Record<string, number>>('/api/cache') })
  const [confirmClear, setConfirmClear] = useState(false)
  const clear = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<{ removed: number; freedBytes: number }>('/api/downloads/clear?scope=completed'),
    onSuccess: () => {
      setConfirmClear(false)
      void qc.invalidateQueries({ queryKey: ['cache'] })
      refreshDownloads(qc)
    },
  })
  const preview = useMutation({
    meta: { inline: true },
    mutationFn: () => api.get<OrphanResult>('/api/cache/orphans'),
  })
  const orphans = useMutation({
    meta: { inline: true },
    mutationFn: (names: string[]) => api.post<OrphanResult>('/api/cache/orphans', { names }),
    onSuccess: () => {
      preview.reset()
      qc.invalidateQueries({ queryKey: ['cache'] })
    },
  })
  const found = useHeldData(preview)
  const cleared = useHeldData(clear)
  const removedOrphans = useHeldData(orphans)

  if (f.loading) return <Skeleton className="h-48 w-full" />
  if (f.failed) return f.failed

  return (
    <div className="space-y-4">
      <Section
        title="Space"
        hint="Watched episodes stay for an instant rewatch; the oldest go first. Your downloads don't count."
        keywords="cache disk"
      >
        <BudgetRow f={f} />
        <Row
          label="Auto-delete watched"
          hint={
            {
              off: 'Watched episodes stay until the budget is full.',
              now: 'Each goes as soon as it is watched.',
              keep2: 'Keeps the one before, so going back is free.',
            }[f.value('cache.autodelete') || 'off']
          }
          keywords="remove clean up"
        >
          <div ref={deleteSpot} className="contents">
            {deleteChoice.asking ? (
              <AutoDeleteAsk choice={deleteChoice} />
            ) : (
              <ValueMenu
                value={f.value('cache.autodelete') || 'off'}
                onChange={(v) => void deleteChoice.choose(v)}
                options={[
                  { value: 'off', label: 'Off' },
                  { value: 'now', label: 'Right after watching' },
                  { value: 'keep2', label: 'Once two more are watched' },
                ]}
              />
            )}
          </div>
        </Row>
        {(f.value('cache.autodelete') || 'off') !== 'off' && (
          <Row
            label="Also delete downloaded episodes"
            hint="Episodes you kept go too, once watched."
            under
          >
            {confirmPurge ? (
              <div className="flex flex-wrap items-center justify-end gap-2">
                <ConfirmInline
                  label="Delete them too"
                  note="Kept ones already watched go now, for good"
                  onConfirm={() => {
                    f.set('cache.autodelete_downloads', 'true')
                    setConfirmPurge(false)
                  }}
                  onCancel={() => setConfirmPurge(false)}
                />
              </div>
            ) : (
              <Switch
                on={f.get('cache.autodelete_downloads')}
                onChange={(v) => (v ? setConfirmPurge(true) : f.set('cache.autodelete_downloads', 'false'))}
              />
            )}
          </Row>
        )}
      </Section>

      <Section title="Clean up" keywords="cache disk">
        <Row
          label="In use"
          hint={
            clear.isError
              ? (clear.error as Error).message
              : cleared && cleared.removed === 0
                ? "Nothing to clear: what's cached is playing, still downloading, or kept."
                : [
                    cleared && `Cleared ${cleared.removed} download${cleared.removed === 1 ? '' : 's'}, freed ${bytes(cleared.freedBytes)}`,
                    cache.data
                      ? `${bytes(Number(cache.data.bytes ?? 0))} cached · ${bytes(Number(cache.data.keptBytes ?? 0))} downloaded`
                      : 'Loading…',
                  ]
                    .filter(Boolean)
                    .join(' · ')
          }
        >
          {confirmClear ? (
            <ConfirmInline
              label={clear.isPending ? 'Clearing…' : 'Clear cache'}
              note="Streamed episodes go; what's playing or downloading, and downloads you keep, stay"
              pending={clear.isPending}
              onConfirm={() => clear.mutate()}
              onCancel={() => setConfirmClear(false)}
            />
          ) : (
            <button onClick={() => setConfirmClear(true)} className={buttonClass()}>
              Clear cache
            </button>
          )}
        </Row>
        <Row
          label="Orphaned files"
          hint={
            removedOrphans
              ? `Removed ${removedOrphans.removed} · freed ${bytes(removedOrphans.freedBytes)}${
                  removedOrphans.kept?.length ? ` · kept ${removedOrphans.kept.length} now in use` : ''
                }`
              : found
                ? found.removed === 0
                  ? 'Nothing orphaned.'
                  : `${found.removed} found · ${bytes(found.freedBytes)}`
                : 'Files left by a crash or a delete outside Yoru.'
          }
          keywords="leftover clean up"
        >
          {found && found.removed > 0 ? (
            <div className="flex gap-2">
              <ConfirmInline
                label={orphans.isPending ? 'Deleting…' : `Delete ${found.removed}`}
                onConfirm={() => orphans.mutate(found.files.map((f) => f.name))}
                onCancel={() => preview.reset()}
                pending={orphans.isPending}
              />
            </div>
          ) : (
            <button
              onClick={() => {
                orphans.reset()
                preview.mutate()
              }}
              disabled={preview.isPending}
              className={buttonClass()}
            >
              {preview.isPending ? 'Looking…' : 'Find'}
            </button>
          )}
        </Row>
        {found && found.removed > 0 && (
          <ul className="my-3 max-h-40 overflow-y-auto rounded-md bg-base-950 px-3 py-2 font-mono text-xs text-base-400 scrollbar-thin">
            {found.files.map((f) => (
              <li key={f.name} className="flex justify-between gap-4">
                <span className="truncate">{f.name}</span>
                <span className="shrink-0">{bytes(f.bytes)}</span>
              </li>
            ))}
          </ul>
        )}
        {(preview.error ?? orphans.error) && (
          <p className="py-3 text-xs text-red-300">{((preview.error ?? orphans.error) as Error).message}</p>
        )}
      </Section>

      <WhereSection />
    </div>
  )
}

function DownloadsTab() {
  const f = useFlag()
  if (f.loading) return <Skeleton className="h-64 w-full" />
  if (f.failed) return f.failed

  return (
    <div className="space-y-4">
      <Section
        title="Release sites"
        hint="Where Yoru looks for episodes."
        keywords="indexer nyaa tokyotosho torrent sites sources search"
      >
        <SitesEditor />
      </Section>
      <Section title="Next episode" keywords="download ahead while you watch prefetch">
        <Row
          label="Find the next episode early"
          hint="Looks up its release, a next season or film too. Downloads nothing."
          keywords="prefetch prepare search ahead of time sequel"
        >
          <Switch on={f.get('playback.prepare_next')} onChange={(v) => f.set('playback.prepare_next', String(v))} />
        </Row>
        <Row
          label="Load its start near the end"
          hint="In the last 3 minutes, loads a few MB so it starts at once, then waits."
          keywords="prefetch preload ready warm buffer fast start"
        >
          <Switch on={f.get('playback.ready_next')} onChange={(v) => f.set('playback.ready_next', String(v))} />
        </Row>
        <Row
          label="Download ahead while watching"
          hint="Downloads whole episodes while one plays. Leave off on a slow line."
          keywords="prefetch preload next"
        >
          <ValueMenu
            value={f.get('cache.prefetch_next') ? (f.value('cache.prefetch_count') === '2' ? '2' : '1') : '0'}
            onChange={(v) => {
              if (v !== '0') f.set('cache.prefetch_count', v)
              f.set('cache.prefetch_next', String(v !== '0'))
            }}
            options={[
              { value: '0', label: 'Off' },
              { value: '1', label: 'Next episode' },
              { value: '2', label: 'Next 2 episodes' },
            ]}
          />
        </Row>
        <Row
          label="Carry on into the next season"
          hint={
            f.get('cache.prefetch_next')
              ? 'At a finale, downloads the next season or film too.'
              : 'Needs Download ahead while watching.'
          }
          keywords="prefetch sequel season finale"
          under
        >
          <Switch
            on={f.get('cache.prefetch_next') && f.get('cache.prefetch_sequel')}
            disabled={!f.get('cache.prefetch_next')}
            onChange={(v) => f.set('cache.prefetch_sequel', String(v))}
          />
        </Row>
        <Row
          label="Keep whole episode"
          hint="Finishes downloading after you stop, so coming back is instant."
          keywords="finish complete"
        >
          <Switch on={f.get('cache.prefetch_full')} onChange={(v) => f.set('cache.prefetch_full', String(v))} />
        </Row>
      </Section>

      <Section title="Queue" keywords="while you watch">
        <Row
          label="Download queue while watching"
          hint="Pausing gives the episode you're watching the whole connection."
          keywords="pause queued wait"
        >
          <ValueMenu
            value={f.value('downloads.while_watching') || 'pause'}
            onChange={(v) => f.set('downloads.while_watching', v)}
            options={[
              { value: 'pause', label: 'Pause while the episode is still arriving' },
              { value: 'continue', label: 'Never pause' },
            ]}
          />
        </Row>
        <Row
          label="Downloads at once"
          hint="One finishes each episode soonest."
          keywords="parallel simultaneous concurrent queue"
        >
          <ValueMenu value={f.value('downloads.parallel') || '1'} onChange={(v) => f.set('downloads.parallel', v)} options={PACES} />
        </Row>
      </Section>

      <Section title="Quality" hint="What Yoru picks when it finds an episode." keywords="releases">
        <Row
          label="Preferred quality"
          hint={
            (f.value('quality.prefer') || 'best') === 'best'
              ? 'The best release there is, 1080p first.'
              : 'The best release up to this; a bigger one only when nothing smaller exists.'
          }
          keywords="resolution 1080p 720p 480p quality data saver"
        >
          <ValueMenu
            value={f.value('quality.prefer') || 'best'}
            onChange={(v) => f.set('quality.prefer', v)}
            options={[
              { value: 'best', label: 'Best available' },
              { value: '720p', label: 'Up to 720p' },
              { value: '480p', label: 'Up to 480p' },
            ]}
          />
        </Row>
        <Row
          label="Preferred video format"
          hint={
            {
              av1: 'Smaller files. Older phones use more battery playing it.',
              hevc: 'Plays smoothly on almost every phone, TV and PC.',
              any: 'Resolution, source, seeders and groups decide.',
            }[f.value('quality.codec') || 'hevc'] ?? ''
          }
          keywords="codec av1 hevc h265 x265 format encode"
        >
          <ValueMenu
            value={f.value('quality.codec') || 'hevc'}
            onChange={(v) => f.set('quality.codec', v)}
            options={[
              { value: 'av1', label: 'AV1 first' },
              { value: 'hevc', label: 'HEVC first' },
              { value: 'any', label: 'No preference' },
            ]}
          />
        </Row>
        <Row
          label="Largest automatic episode"
          hint="Bigger releases are left for you to pick. Films scale by runtime."
          keywords="size limit remux 4k gb"
        >
          <ValueMenu
            value={f.value('quality.max_auto_bytes') || '3221225472'}
            onChange={(v) => f.set('quality.max_auto_bytes', v)}
            options={[
              { value: '2147483648', label: '2 GB' },
              { value: '3221225472', label: '3 GB' },
              { value: '5368709120', label: '5 GB' },
              { value: '10737418240', label: '10 GB' },
              { value: '0', label: 'No limit' },
            ]}
          />
        </Row>
        <Row
          label="Allow 10-bit H.264 (Hi10P)"
          hint="Heavy on the CPU. Off, it's only a last resort."
          keywords="hi10p codec"
        >
          <Switch on={f.get('quality.allow_hi10p')} onChange={(v) => f.set('quality.allow_hi10p', String(v))} />
        </Row>
      </Section>

      <Section title="Release groups" keywords="releases fansub">
        <PreferGroups f={f} />
        <AvoidRows f={f} />
      </Section>

      <Section title="Auto-download" hint="Picked by the rules above." keywords="automatic">
        <Row label="Auto-download followed anime" hint="New episodes of shows you follow download by themselves." keywords="automatic new episodes">
          <Switch on={f.get('autodownload.enabled')} onChange={(v) => f.set('autodownload.enabled', String(v))} />
        </Row>
        <Row
          label="Wait for a better release"
          hint={
            (f.value('autodownload.wait_hours') || '0') === '0'
              ? 'Takes the first good release. A fixed v2 still replaces it.'
              : `Waits up to ${waitLabel(f.value('autodownload.wait_hours'))} for a preferred group or the top resolution, then takes the best there is.`
          }
          keywords="wait upgrade preferred group better release v2 repack"
        >
          <ValueMenu
            value={f.value('autodownload.wait_hours') || '0'}
            onChange={(v) => f.set('autodownload.wait_hours', v)}
            options={WAITS}
          />
        </Row>
        <AutoDownloadPreview />
      </Section>

      <Section title="Connection">
        <SpeedLimitRow f={f} />
        <Row
          label="Show speeds in"
          hint="8 Mbps is about 1 MB/s."
          keywords="mbps mb/s units"
        >
          <ValueMenu
            value={f.value('display.speed') || 'mbps'}
            onChange={(v) => f.set('display.speed', v)}
            options={[
              { value: 'mbps', label: 'Mbps' },
              { value: 'mbs', label: 'MB/s' },
            ]}
          />
        </Row>
        <TorrentNetworkRow f={f} />
        <Row
          label="Sharing"
          hint={
            f.value('downloads.upload') === 'never'
              ? 'Downloads get slower: peers favour those who share back.'
              : 'Shares only while downloading, so peers keep sending to you.'
          }
          keywords="upload seed seeding"
        >
          <ValueMenu
            value={f.value('downloads.upload') || 'while_downloading'}
            onChange={(v) => f.set('downloads.upload', v)}
            options={[
              { value: 'while_downloading', label: 'While downloading' },
              { value: 'never', label: 'Never' },
            ]}
          />
        </Row>
        <PeersFirewallRow />
      </Section>
    </div>
  )
}

interface PeersFirewall {
  status: { supported: boolean; firewall?: string; hint?: string; command?: string }
  port: number
  allowed: boolean
  blocked: boolean
}

function PeersFirewallRow() {
  const qc = useQueryClient()
  const access = useAccess()
  const host = !!access.data?.host
  const shown = useShownBySearch('firewall peers torrent port windows')
  const fw = useQuery({
    queryKey: ['torrent-firewall'],
    queryFn: () => api.get<PeersFirewall>('/api/torrent/firewall'),
    enabled: host && shown,
  })
  const allow = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<PeersFirewall>('/api/torrent/firewall'),
    onSuccess: (data) => qc.setQueryData(['torrent-firewall'], data),
  })
  if (!host || !fw.data) return null
  const { status, port, allowed, blocked } = fw.data

  if (!status.supported) {
    if (!status.firewall) return null
    return (
      <Row label="Incoming peers" hint={status.hint} keywords="firewall port" stacked>
        {status.command && (
          <code className="block rounded bg-base-900 px-2 py-1.5 text-xs break-all text-accent-300 select-all">
            {status.command}
          </code>
        )}
      </Row>
    )
  }

  const hint = allow.isError
    ? (allow.error as Error).message
    : allowed
      ? `Peers can connect to Yoru on port ${port}.`
      : blocked
        ? 'Windows Firewall is blocking Yoru, probably from an earlier Cancel on its prompt. Downloads find fewer peers.'
        : `Windows Firewall keeps peers from connecting in on port ${port}. Downloads still work, from fewer peers.`
  return (
    <Row label="Incoming peers" hint={hint} keywords="firewall port">
      {allowed ? (
        <span className="text-sm text-emerald-300">✓ Allowed</span>
      ) : (
        <button onClick={() => allow.mutate()} disabled={allow.isPending} className={buttonClass('secondary', 'sm')}>
          {allow.isPending ? 'Waiting for Windows…' : 'Allow'}
        </button>
      )}
    </Row>
  )
}

const BUDGETS_GB = [5, 10, 20, 40, 80]

function BudgetRow({ f }: { f: ReturnType<typeof useFlag> }) {
  const custom = useCustomValue({
    value: f.value('cache.budget_bytes'),
    presets: BUDGETS_GB.map((gb) => ({ value: String(gb * 1024 ** 3), label: `${gb} GB` })),
    label: (v) => `${+(Number(v) / 1024 ** 3).toFixed(2)} GB`,
    unit: 'GB',
    scale: 1024 ** 3,
    range: f.range('cache.budget_bytes'),
    onChange: (v) => f.set('cache.budget_bytes', v),
  })
  return (
    <Row label="Budget" hint="How much watched episodes may take." keywords="size space gb cache custom" below={custom.below}>
      <ValueMenu value={f.value('cache.budget_bytes')} onChange={custom.pick} options={custom.options} />
    </Row>
  )
}

const SPEED_LIMITS: Record<SpeedUnit, number[]> = {
  mbps: [5, 10, 20, 40, 80].map((m) => (m * 1_000_000) / 8),
  mbs: [1, 2, 3, 5, 10].map((m) => m * 1024 ** 2),
}
const STREAM_BYTES = 1_000_000

function SpeedLimitRow({ f }: { f: ReturnType<typeof useFlag> }) {
  const unit: SpeedUnit = f.value('display.speed') === 'mbs' ? 'mbs' : 'mbps'
  const limit = Number(f.value('downloads.limit_bytes')) || 0
  const custom = useCustomValue({
    value: String(limit),
    presets: [{ value: '0', label: 'No limit' }, ...SPEED_LIMITS[unit].map((b) => ({ value: String(b), label: speedLimit(b, unit) }))],
    label: (v) => speedLimit(Number(v), unit),
    unit: unit === 'mbs' ? 'MB/s' : 'Mbps',
    scale: unit === 'mbs' ? 1024 ** 2 : 125_000,
    range: f.range('downloads.limit_bytes'),
    onChange: (v) => f.set('downloads.limit_bytes', v),
  })
  return (
    <Row
      label="Download speed limit"
      keywords="bandwidth throttle cap custom"
      hint={
        limit > 0 && limit < STREAM_BYTES
          ? `Under about ${speedLimit(STREAM_BYTES, unit)} a 1080p episode plays faster than it downloads, so it stops to wait.`
          : 'Leaves room for everything else. Streaming counts too.'
      }
      below={custom.below}
    >
      <ValueMenu value={String(limit)} onChange={custom.pick} options={custom.options} />
    </Row>
  )
}

interface TorrentNetwork {
  adapters: { name: string; addresses: string[]; vpn: boolean }[]
  network: { adapter: string; address?: string; waiting: boolean }
}

function TorrentNetworkRow({ f }: { f: ReturnType<typeof useFlag> }) {
  const access = useAccess()
  const host = !!access.data?.host
  const shown = useShownBySearch('network adapter vpn torrents')
  const net = useQuery({
    queryKey: ['network'],
    queryFn: () => api.get<TorrentNetwork>('/api/network'),
    enabled: host && shown,
    refetchInterval: 5000,
  })
  if (!host || !net.data) return null
  const chosen = f.value('downloads.adapter')
  const { adapters, network } = net.data
  const missing = chosen && !adapters.some((a) => a.name === chosen)

  let hint =
    "Pick your VPN's adapter to keep torrents on it. Only torrents use it."
  if (chosen && network.waiting) {
    hint = `Waiting for ${chosen} to connect. Downloads stay paused until it does; nothing goes out over your normal connection.`
  } else if (chosen) {
    hint =
      `Torrents use only ${chosen}${network.address ? ` (${network.address})` : ''} and pause if it disconnects. ` +
      'The VPN must allow torrent traffic, and peers can rarely connect in through one, so expect fewer peers and slower downloads.'
  }
  return (
    <Row label="Network for torrents" hint={hint} keywords="vpn adapter interface">
      <ValueMenu
        value={chosen}
        onChange={(v) => f.set('downloads.adapter', v)}
        options={[
          { value: '', label: 'Any network' },
          ...(missing ? [{ value: chosen, label: `${chosen} (not connected)` }] : []),
          ...adapters.map((a) => ({ value: a.name, label: `${a.name} · ${a.addresses[0]}${a.vpn ? ' · VPN' : ''}` })),
        ]}
      />
    </Row>
  )
}

interface PreviewRow {
  animeId: number
  title: string
  episode?: number
  state: 'download' | 'wait' | 'blocked' | 'none' | 'have' | 'queued' | 'taken' | 'current'
  release?: string
  size?: number
  reason?: string
}

function previewWords(row: PreviewRow): string {
  switch (row.state) {
    case 'download':
      return `Would download ${row.release} · ${bytes(row.size ?? 0)}`
    case 'wait':
      return `Would hold it: ${row.reason}. Best so far: ${row.release}`
    case 'blocked':
      return `Left for you to choose: ${row.reason}`
    case 'none':
      return `Nothing to take: ${row.reason}`
    case 'have':
      return 'Already downloaded'
    case 'queued':
      return 'In the download queue'
    case 'taken':
      return 'Found before but not downloaded, and auto-download takes an episode once. Choose a release to get it.'
    default:
      return 'Up to date: nothing new has aired'
  }
}

function AutoDownloadPreview() {
  const qc = useQueryClient()
  const preview = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<{ items: PreviewRow[] }>('/api/releases/preview'),
  })
  const pick = useMutation({
    meta: { inline: true },
    mutationFn: (p: { animeId: number; episode: number; infoHash: string; title: string }) =>
      api.post('/api/download/release', p),
    onSuccess: (_, p) => {
      setQueued((prev) => new Set(prev).add(p.animeId))
      return refreshDownloads(qc)
    },
  })
  const [queued, setQueued] = useState<ReadonlySet<number>>(new Set())
  const [picking, setPicking] = useState<{ animeId: number; episode: number } | null>(null)
  const rows = useHeldData(preview)?.items

  return (
    <>
      <Row
        label="Preview auto-download"
        hint={
          preview.isError
            ? (preview.error as Error).message
            : pick.isError
              ? (pick.error as Error).message
              : 'What it would take next for each show it follows, and why. Nothing is downloaded.'
        }
        keywords="auto download check dry run why"
      >
        <button onClick={() => preview.mutate()} disabled={preview.isPending} className={buttonClass()}>
          {preview.isPending ? 'Searching…' : rows ? 'Preview again' : 'Preview'}
        </button>
      </Row>
      {rows &&
        (rows.length === 0 ? (
          <p className="pb-3 text-sm text-base-400">No show you follow has auto-download on.</p>
        ) : (
          <ul className="divide-y divide-white/6 pb-2">
            {rows.map((row) => (
              <li key={row.animeId} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2">
                <div className="min-w-0 flex-1 basis-64">
                  <p className="truncate text-sm text-base-100">
                    {row.title}
                    {row.episode ? <span className="text-base-400"> · Episode {row.episode}</span> : null}
                  </p>
                  <p className="text-xs text-base-400">{previewWords(row)}</p>
                </div>
                {row.episode && row.state !== 'have' && row.state !== 'current' &&
                  (queued.has(row.animeId) ? (
                    <span className="text-xs font-medium text-emerald-300">Queued</span>
                  ) : (
                    <button
                      onClick={() => setPicking({ animeId: row.animeId, episode: row.episode! })}
                      className={cx(buttonClass(), 'pointer-coarse:min-h-11')}
                    >
                      Choose release
                    </button>
                  ))}
              </li>
            ))}
          </ul>
        ))}
      {picking && (
        <ReleasePicker
          animeId={picking.animeId}
          episode={picking.episode}
          purpose="download"
          onClose={() => setPicking(null)}
          onPick={(infoHash, title) => {
            pick.mutate({ ...picking, infoHash, title })
            setPicking(null)
          }}
        />
      )}
    </>
  )
}

function PreferGroups({ f }: { f: ReturnType<typeof useFlag> }) {
  return (
    <ListPref
      f={f}
      setting="release.prefer_groups"
      label="Preferred release groups"
      hint="Comma separated. A match ranks higher."
      placeholder="SubsPlease, Erai-raws"
      keywords="fansub uploader"
    />
  )
}

function AvoidRows({ f }: { f: ReturnType<typeof useFlag> }) {
  return (
    <>
      <ListPref
        f={f}
        setting="release.avoid_groups"
        label="Avoided release groups"
        hint="Comma separated. Never picked on their own."
        placeholder="Group, Another"
        keywords="block ban fansub uploader exclude"
      />
      <ListPref
        f={f}
        setting="release.exclude_terms"
        label="Excluded words"
        hint="Comma separated. Releases named with these are never picked on their own."
        placeholder="x265 mini, CamRip"
        keywords="block filter exclude words terms"
      />
      <Row
        label="Avoid low-quality groups"
        hint={
          f.get('release.avoid_lq')
            ? "TRaSH Guides' low-quality groups are never picked on their own."
            : "TRaSH Guides' low-quality groups rank lower."
        }
        keywords="trash guides lq low quality tier"
      >
        <Switch on={f.get('release.avoid_lq')} onChange={(v) => f.set('release.avoid_lq', String(v))} />
      </Row>
    </>
  )
}

function SkippingSection({ f }: { f: ReturnType<typeof useFlag> }) {
  const finder = useQuery({
    queryKey: ['skip-finder'],
    queryFn: () => api.get<{ available: boolean }>('/api/episode/skips/finder'),
    staleTime: 10 * 60_000,
  })
  return (
    <Section title="Skipping" hint="Button shows a Skip button; Auto skips for you, with Undo. Each show can differ, from its watch page.">
      <Row label="Skip openings" keywords="intro op skip button auto">
        <Segmented
          size="sm"
          label="Skip openings"
          value={skipMode(f.value('playback.autoskip_op'))}
          onChange={(v) => f.set('playback.autoskip_op', v)}
          options={SKIP_MODES}
        />
      </Row>
      <Row label="Skip endings" keywords="outro ed credits skip button auto">
        <Segmented
          size="sm"
          label="Skip endings"
          value={skipMode(f.value('playback.autoskip_ed'))}
          onChange={(v) => f.set('playback.autoskip_ed', v)}
          options={SKIP_MODES}
        />
      </Row>
      <Row
        label="Keep the songs on a first and last episode"
        hint="A first episode's opening and a finale's ending still play."
        keywords="first episode finale opening ending songs"
        under
      >
        <Switch
          on={f.get('playback.skip_keep_bookends')}
          onChange={(v) => f.set('playback.skip_keep_bookends', String(v))}
        />
      </Row>
      <Row label="Skip recap scenes" hint="The part that retells the last episode." keywords="recap previously">
        <Switch on={f.get('playback.autoskip_recap')} onChange={(v) => f.set('playback.autoskip_recap', String(v))} />
      </Row>
      <Row
        label="Skip previews"
        hint="Next-episode previews and eyecatch breaks."
        keywords="preview next episode eyecatch"
      >
        <Switch on={f.get('playback.autoskip_preview')} onChange={(v) => f.set('playback.autoskip_preview', String(v))} />
      </Row>
      <ListPref
        f={f}
        setting="playback.skip_chapters"
        label="More chapters to skip"
        hint="Comma separated. Chapters named with these are skipped."
        placeholder="Sponsor, Logo"
        keywords="chapters skip names custom"
      />
      <Row
        label="Find openings and endings"
        hint={
          finder.data?.available === false
            ? "This computer's ffmpeg lacks chromaprint, so only chapters and AniSkip are used."
            : "When chapters and AniSkip don't know them, Yoru finds them by sound."
        }
        keywords="detect find intro chromaprint"
      >
        <span className={cx('text-xs', finder.data?.available === false ? 'text-amber-300' : 'text-base-400')}>
          {finder.isPending ? '' : finder.data?.available ? 'Available' : 'Unavailable'}
        </span>
      </Row>
      <Row
        label="Share skip times with AniSkip"
        hint="Sends missing times and votes, anonymously. Only the show, episode and times."
        keywords="aniskip share submit vote contribute"
      >
        <Switch on={f.get('skips.share')} onChange={(v) => f.set('skips.share', String(v))} />
      </Row>
    </Section>
  )
}

function ListPref({
  f,
  setting,
  label,
  hint,
  placeholder,
  keywords,
}: {
  f: ReturnType<typeof useFlag>
  setting: string
  label: string
  hint: string
  placeholder: string
  keywords: string
}) {
  const wide = useMediaQuery('(min-width: 40rem)')
  const stored: string[] = (() => {
    try {
      const parsed = JSON.parse(f.value(setting) || '[]')
      return Array.isArray(parsed) ? parsed : []
    } catch {
      return []
    }
  })()
  const saved = stored.join(', ')
  const [text, setText] = useState(saved)
  const [shown, setShown] = useState(saved)
  const [focused, setFocused] = useState(false)
  if (shown !== saved && !focused) {
    setShown(saved)
    setText(saved)
  }

  const setGroups = useSetPref()
  const save = () => {
    const items = text.split(',').map((g) => g.trim()).filter(Boolean)
    if (items.join(',') !== stored.join(',')) setGroups.mutate({ key: setting, value: JSON.stringify(items) })
  }

  return (
    <Row label={label} hint={hint} keywords={keywords} stacked={!wide}>
      <TextInput
        value={text}
        onChange={(e) => setText(e.target.value)}
        onFocus={() => setFocused(true)}
        onBlur={() => {
          setFocused(false)
          save()
        }}
        onKeyDown={(e) => e.key === 'Enter' && (e.target as HTMLInputElement).blur()}
        placeholder={placeholder}
        aria-label={label}
        className={wide ? 'w-56' : 'w-full'}
      />
      <SaveHint state={setGroups} />
    </Row>
  )
}

function PictureSection({ host }: { host: boolean }) {
  const profile = useProfile().data
  const user = useTrackers().data?.trackers.find((t) => t.connected && t.user)?.user
  const { upload, remove } = useAvatarEdit()
  const input = useRef<HTMLInputElement>(null)
  const [picked, setPicked] = useState<File | null>(null)
  const own = profile?.avatar === 'own'
  const from = profile?.avatar === 'anilist' ? 'From AniList. ' : profile?.avatar === 'mal' ? 'From MyAnimeList. ' : ''
  const failed = upload.isError ? upload.error : remove.isError ? remove.error : null
  const saved = profile?.shown ?? ''
  return (
    <Section title="Profile" keywords="avatar photo profile image picture name nickname rename">
      <Row
        label="Name"
        hint={host ? 'How you appear in Yoru and to friends in rooms.' : 'Changed on the computer Yoru runs on.'}
        keywords="name nickname rename display anilist myanimelist"
        stacked
      >
        <NameChoice host={host} />
      </Row>
      <Row
        label="Picture"
        hint={host ? `${from}Shown in Yoru and to friends in rooms.` : 'Changed on the computer Yoru runs on.'}
        keywords="avatar photo upload"
      >
        <div className="flex flex-wrap items-center justify-end gap-2">
          <Avatar name={saved || user} className="size-12" letter="text-xl" />
          <input
            ref={input}
            type="file"
            accept="image/*"
            hidden
            onChange={(e) => {
              const file = e.target.files?.[0]
              e.target.value = ''
              if (file) setPicked(file)
            }}
          />
          {picked && (
            <AvatarEditor
              file={picked}
              onCancel={() => setPicked(null)}
              onSave={(image) => {
                setPicked(null)
                upload.mutate(image)
              }}
            />
          )}
          <Button onClick={() => input.current?.click()} disabled={!host || upload.isPending}>
            {upload.isPending ? 'Saving…' : own ? 'Change' : 'Upload'}
          </Button>
          {own && (
            <Button variant="ghost" onClick={() => remove.mutate()} disabled={!host || remove.isPending}>
              Remove
            </Button>
          )}
        </div>
      </Row>
      {failed && <p className="py-3 text-xs text-red-300">{(failed as Error).message}</p>}
    </Section>
  )
}

function AccountsTab() {
  const f = useFlag()
  const trackers = useTrackers()
  const access = useAccess()
  const host = access.data?.host !== false

  return (
    <div className="space-y-4">
      <PictureSection host={host} />
      {trackers.isPending || access.isPending ? (
        <Skeleton className="h-64 w-full" />
      ) : trackers.isError && !trackers.data ? (
        <ErrorState error={trackers.error} retry={() => void trackers.refetch()} />
      ) : (
        trackers.data?.trackers.map((tracker) => (
          <TrackerCard key={tracker.provider} tracker={tracker} host={host} />
        ))
      )}
      {!f.failed && !f.loading && trackers.data?.trackers.some((t) => t.connected) && <SyncSection f={f} />}
      {f.failed ?? (!f.loading && <DiscordSection f={f} />)}
    </div>
  )
}

const SYNC_MINUTES = [5, 15, 30, 60, 360, 1440]

function every(seconds: number): string {
  const minutes = seconds / 60
  if (minutes < 60) return `Every ${+minutes.toFixed(1)} min`
  const hours = minutes / 60
  if (hours < 24) return hours === 1 ? 'Every hour' : `Every ${+hours.toFixed(1)} hours`
  const days = hours / 24
  return days === 1 ? 'Every day' : `Every ${+days.toFixed(1)} days`
}

function SyncSection({ f }: { f: ReturnType<typeof useFlag> }) {
  const on = f.get('sync.auto')
  const range = f.range('sync.poll_seconds')
  const seconds = String(Math.max(Number(f.value('sync.poll_seconds')) || 0, range?.min ?? 0))
  const custom = useCustomValue({
    value: seconds,
    presets: SYNC_MINUTES.map((m) => ({ value: String(m * 60), label: every(m * 60) })),
    label: (v) => every(Number(v)),
    unit: 'min',
    scale: 60,
    range,
    onChange: (v) => f.set('sync.poll_seconds', v),
  })
  return (
    <Section title="Sync" hint="Your changes are sent right away." keywords="tracker anilist myanimelist mal list">
      <Row label="Check your list for changes" hint="Brings in what you change on the site. Merges, never deletes." keywords="auto sync pull import">
        <Switch on={on} onChange={(v) => f.set('sync.auto', String(v))} />
      </Row>
      {on && (
        <Row label="How often" keywords="sync interval minutes custom" below={custom.below}>
          <ValueMenu value={seconds} onChange={custom.pick} options={custom.options} />
        </Row>
      )}
    </Section>
  )
}

function TrackerCard({ tracker, host }: { tracker: Tracker; host: boolean }) {
  const qc = useQueryClient()
  const [clientId, setClientId] = useState(tracker.clientId)
  const [secret, setSecret] = useState('')
  const [editing, setEditing] = useState(!tracker.configured && host && !tracker.tokenUrl)
  const quick = !tracker.configured && host ? tracker.tokenUrl : undefined
  const [pasting, setPasting] = useState(false)
  const [pasted, setPasted] = useState('')
  const connect = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post('/api/auth/token', { token: pasted }),
    onSuccess: () => {
      setPasted('')
      setPasting(false)
      qc.invalidateQueries({ queryKey: ['trackers'] })
      void qc.invalidateQueries({ queryKey: ['profile'] })
    },
  })

  const save = useMutation({
    meta: { inline: true },
    mutationFn: () =>
      api.post('/api/trackers', {
        provider: tracker.provider,
        clientId,
        clientSecret: secret === '' && tracker.hasSecret ? undefined : secret,
      }),
    onSuccess: () => {
      setSecret('')
      setEditing(false)
      qc.invalidateQueries({ queryKey: ['trackers'] })
      void qc.invalidateQueries({ queryKey: ['profile'] })
    },
  })

  const importFavs = useMutation({
    meta: { inline: true },
    mutationFn: () =>
      api.post<{ found: number; matched: number; favourited: number; unmatched: number }>(
        '/api/mal/favourites/import',
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['bookmarks'] }),
  })
  const favs = useHeldData(importFavs)

  const status = tracker.reconnect
    ? `${tracker.name} refused the saved login. Reconnect to resume syncing.`
    : tracker.connected
      ? tracker.user ? `Connected as ${tracker.user}` : 'Connected'
      : tracker.configured
        ? 'Set up, not connected'
        : tracker.tokenUrl
          ? 'Not connected'
          : 'Not set up'

  const loginPath = tracker.provider === 'anilist' ? '/api/auth/login' : '/api/mal/auth/login'
  const logoutPath =
    tracker.provider === 'anilist' ? '/api/auth/logout' : '/api/mal/auth/logout'

  const [confirmingOut, setConfirmingOut] = useState(false)
  const logout = useMutation({
    mutationFn: () => api.post(logoutPath),
    onSuccess: () => {
      setConfirmingOut(false)
      qc.invalidateQueries({ queryKey: ['trackers'] })
      void qc.invalidateQueries({ queryKey: ['profile'] })
    },
  })

  return (
    <Section
      title={tracker.name}
      hint={
        tracker.provider === 'anilist'
          ? 'Progress syncs automatically as you watch.'
          : 'Optional second tracker, kept in step from the same local progress.'
      }
      keywords="tracker sync list account login mal"
    >
      <Row label={status} hint={host ? undefined : 'Connected and changed on the computer Yoru runs on.'}>
        <div className="flex flex-wrap justify-end gap-2">
          {tracker.configured && host && (
            <a
              href={loginPath}
              className={buttonClass('primary')}
            >
              {tracker.connected ? 'Reconnect' : 'Connect'}
            </a>
          )}
          {quick && (
            <a
              href={quick}
              target="_blank"
              rel="noreferrer"
              onClick={() => {
                setPasting(true)
                setEditing(false)
              }}
              className={buttonClass('primary')}
            >
              {tracker.connected ? 'Reconnect' : 'Connect'}
            </a>
          )}
          {host && (
            <button
              onClick={() => setEditing((open) => !open)}
              className={buttonClass()}
            >
              {editing ? 'Cancel' : tracker.configured ? 'Edit keys' : quick ? 'Use my own client' : 'Add keys'}
            </button>
          )}
          {tracker.provider === 'mal' && tracker.connected && (
            <button
              onClick={() => importFavs.mutate()}
              disabled={importFavs.isPending}
              title="MyAnimeList's API cannot sync favourites; this copies them over once"
              className={buttonClass()}
            >
              {importFavs.isPending ? 'Importing…' : 'Import favourites'}
            </button>
          )}

          {tracker.connected &&
            host &&
            (confirmingOut ? (
              <ConfirmInline
                label="Disconnect"
                onConfirm={() => logout.mutate()}
                onCancel={() => setConfirmingOut(false)}
                pending={logout.isPending}
              />
            ) : (
              <button
                onClick={() => setConfirmingOut(true)}
                className={buttonClass()}
              >
                Disconnect
              </button>
            ))}
        </div>
      </Row>

      {favs && (
        <p className="py-3 text-xs text-base-400">
          {favs.favourited} favourited of {favs.found} on MyAnimeList
          {favs.unmatched > 0 && `, ${favs.unmatched} not in the catalogue`}.
        </p>
      )}
      {importFavs.isError && (
        <p className="py-3 text-xs text-red-300">{(importFavs.error as Error).message}</p>
      )}

      {confirmingOut && (
        <p className="py-3 text-xs text-base-500">
          Forgets the account on this machine. Watch history stays. The
          authorisation remains on your {tracker.name} account until you remove
          it there.
        </p>
      )}

      {tracker.connected && tracker.provider === 'anilist' && <ImportRow />}

      {pasting && quick && (
        <div className="my-3 space-y-3 rounded-lg border border-base-850 bg-base-950/40 p-3">
          <p className="text-xs text-base-400">
            Approve Yoru on the AniList page that opened, then paste the code it shows here.
          </p>
          <Field label="Code from AniList" value={pasted} onChange={setPasted} secret />
          <div className="flex flex-wrap items-center gap-2">
            <button
              onClick={() => connect.mutate()}
              disabled={connect.isPending || pasted.trim() === ''}
              className={buttonClass('primary')}
            >
              {connect.isPending ? 'Connecting…' : 'Connect'}
            </button>
            <button onClick={() => setPasting(false)} className={buttonClass()}>
              Cancel
            </button>
            {connect.isError && <span className="text-xs text-red-400">{(connect.error as Error).message}</span>}
          </div>
        </div>
      )}

      {editing && (
        <div className="my-3 space-y-3 rounded-lg border border-base-850 bg-base-950/40 p-3">
          <p className="text-xs text-base-400">
            Create an API client at{' '}
            <a
              href={tracker.register}
              target="_blank"
              rel="noreferrer"
              className="text-accent-300 hover:underline"
            >
              {tracker.register.replace('https://', '')}
            </a>
            , then paste its keys here. Give it this redirect URL:
          </p>
          <CopyField value={tracker.redirect} />

          <Field label="Client ID" value={clientId} onChange={setClientId} placeholder="12345" />
          <Field
            label={tracker.secretRequired ? 'Client secret' : 'Client secret (optional)'}
            value={secret}
            onChange={setSecret}
            secret
            placeholder={tracker.hasSecret ? 'Saved. Leave blank to keep' : ''}
          />

          <div className="flex items-center gap-2">
            <button
              onClick={() => save.mutate()}
              disabled={save.isPending || clientId.trim() === ''}
              className={buttonClass('primary')}
            >
              {save.isPending ? 'Saving…' : 'Save'}
            </button>
            {save.isError && (
              <span className="text-xs text-red-300">
                {save.error instanceof Error && save.error.message ? save.error.message : 'Could not save'}
              </span>
            )}
          </div>
        </div>
      )}
    </Section>
  )
}

function Field({
  label,
  value,
  onChange,
  placeholder,
  secret,
}: {
  label: string
  value: string
  onChange: (v: string) => void
  placeholder?: string
  secret?: boolean
}) {
  return (
    <label className="block">
      <span className="mb-1 block text-xs text-base-400">{label}</span>
      <TextInput
        {...(secret ? SECRET : { type: 'text', spellCheck: false, autoComplete: 'off' })}
        value={value}
        placeholder={placeholder}
        onChange={(e) => onChange(e.target.value)}
        className={cx('w-full font-mono', secret && secretClass)}
      />
    </label>
  )
}

function useCopy() {
  const [result, setResult] = useState<'Copied' | "Couldn't copy" | null>(null)
  const copy = async (text: string) => {
    setResult((await copyText(text)) ? 'Copied' : "Couldn't copy")
    window.setTimeout(() => setResult(null), 1500)
  }
  return { label: result ?? 'Copy', copy }
}

function CopyField({ value }: { value: string }) {
  const { label, copy } = useCopy()

  return (
    <div className="flex items-center gap-2">
      <code className="min-w-0 flex-1 truncate rounded-md border border-base-800 bg-base-900 px-2.5 py-1.5 text-xs text-base-200">
        {value}
      </code>
      <button
        onClick={() => void copy(value)}
        className="shrink-0 rounded-md bg-base-800 px-2.5 py-1.5 text-xs text-base-100 hover:bg-base-700"
      >
        {label}
      </button>
    </div>
  )
}

function ImportRow() {
  const qc = useQueryClient()
  const [mode, setMode] = useState<'merge' | 'replace'>('merge')
  const [confirming, setConfirming] = useState(false)

  const sync = useMutation({
    mutationFn: () => api.post(`/api/sync?mode=${mode}`),
    onSuccess: () => {
      setConfirming(false)
      refreshListState(qc)
    },
  })

  const result = useHeldData(sync) as { entries?: number; removed?: number } | undefined

  return (
    <div className="my-3 space-y-2 rounded-lg border border-base-850 bg-base-950/40 p-3">
      <p className="text-xs text-base-400">Bring your AniList list into Yoru.</p>

      <Segmented
        label="Import mode"
        size="sm"
        full
        value={mode}
        onChange={(option) => {
          setMode(option)
          setConfirming(false)
        }}
        options={[
          { value: 'merge', label: 'Merge' },
          { value: 'replace', label: 'Replace' },
        ]}
      />

      <p className="text-xs text-base-500">
        {mode === 'merge'
          ? 'Keeps anything AniList does not have and protects changes you have not pushed yet.'
          : 'Makes your list exactly what AniList holds. Entries only in Yoru are deleted and unpushed changes are overwritten.'}
      </p>

      {mode === 'replace' && confirming ? (
        <div className="flex gap-2">
          <ConfirmInline
            label={sync.isPending ? 'Replacing…' : 'Yes, replace'}
            onConfirm={() => sync.mutate()}
            onCancel={() => setConfirming(false)}
            pending={sync.isPending}
          />
        </div>
      ) : (
        <button
          onClick={() => (mode === 'replace' ? setConfirming(true) : sync.mutate())}
          disabled={sync.isPending}
          className={buttonClass()}
        >
          {sync.isPending ? 'Importing…' : mode === 'merge' ? 'Merge list' : 'Replace list'}
        </button>
      )}

      {result && (
        <p className="text-xs text-base-400">
          Imported {result.entries ?? 0} entries
          {result.removed ? `, removed ${result.removed}` : ''}.
        </p>
      )}
    </div>
  )
}

function LibraryTab() {
  return (
    <div className="space-y-4">
      <Section title="Your own files" hint="Anime already on this computer plays straight from disk, with no torrent." keywords="local files folders library scan disk">
        <LocalFolders />
      </Section>
      <BackupSection />
    </div>
  )
}

function BackupSection() {
  const qc = useQueryClient()
  const host = useAccess().data?.host === true
  const [message, setMessage] = useState('')

  const exportURL = (format: string) => withToken(`/api/library/export?format=${format}`)

  const load = useMutation({
    meta: { inline: true },
    mutationFn: (file: File) =>
      api.upload<{ entries: number; favourites: number; skipped: number }>(
        '/api/library/import',
        file,
      ),
    onSuccess: (rep) => {
      setMessage(
        `Imported ${rep.entries} ${rep.entries === 1 ? 'entry' : 'entries'}` +
          (rep.favourites ? `, ${rep.favourites} favourited` : '') +
          (rep.skipped ? `, ${rep.skipped} skipped` : '') +
          '. Connected trackers get them on the next sync.',
      )
      for (const key of ['library', 'continue', 'bookmarks', 'anime']) {
        void qc.invalidateQueries({ queryKey: [key] })
      }
    },
    onError: (err) => setMessage((err as Error).message),
  })

  return (
    <Section
      title="Backup"
      hint="Your list, ratings and favourites in one file. Importing merges: progress never moves backwards."
      keywords="export import myanimelist xml json"
    >
      <Row label="Export" hint="JSON to import again, text to read">
        <div className="flex gap-2">
          <a
            href={exportURL('json')}
            download
            className={buttonClass()}
          >
            JSON
          </a>
          <a
            href={exportURL('txt')}
            download
            className={buttonClass()}
          >
            Text
          </a>
        </div>
      </Row>

      <Row label="Import" hint="A file exported here, or a MyAnimeList export (.xml or .xml.gz)">
        <label className={cx(buttonClass(), 'cursor-pointer')}>
          {load.isPending ? 'Importing…' : 'Choose file'}
          <input
            type="file"
            accept=".json,.xml,.gz,application/json,text/xml,application/gzip"
            className="hidden"
            disabled={load.isPending}
            onChange={(e) => {
              const file = e.target.files?.[0]
              e.target.value = ''
              if (!file) return
              setMessage('')
              load.mutate(file)
            }}
          />
        </label>
      </Row>

      {message && (
        <p className={cx('py-3 text-xs', load.isError ? 'text-red-300' : 'text-base-400')}>{message}</p>
      )}
      {host && <FullBackupRows />}
    </Section>
  )
}

function FullBackupRows() {
  const [picked, setPicked] = useState<File | null>(null)
  const [restarting, setRestarting] = useState(false)
  const restore = useMutation({
    meta: { inline: true },
    mutationFn: (file: File) => api.upload<{ restart: boolean }>('/api/backup/full', file),
    onSuccess: async (res) => {
      setPicked(null)
      if (!res.restart) return
      setRestarting(true)
      await new Promise((r) => setTimeout(r, 2500))
      for (let i = 0; i < 120; i++) {
        if (await fetch('/api/access', { cache: 'no-store' }).then((r) => r.ok, () => false)) break
        await new Promise((r) => setTimeout(r, 1000))
      }
      window.location.reload()
    },
  })
  return (
    <>
      <Row label="Full backup" hint="Everything: history, settings, devices, downloads and sign-ins. Keep it private.">
        <a href={withToken('/api/backup/full')} download className={buttonClass()}>
          Download
        </a>
      </Row>
      <Row label="Restore a full backup" hint="Replaces everything here, then Yoru restarts. The current data is kept beside it.">
        {picked ? (
          <div className="flex flex-wrap items-center gap-2">
            <ConfirmInline
              label={restore.isPending ? 'Restoring…' : 'Replace everything'}
              pending={restore.isPending}
              onConfirm={() => restore.mutate(picked)}
              onCancel={() => setPicked(null)}
            />
          </div>
        ) : (
          <label className={cx(buttonClass(), 'cursor-pointer')}>
            Choose backup
            <input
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
          </label>
        )}
      </Row>
      {restarting ? (
        <p role="status" className="py-3 text-xs text-base-300">
          Restored. Restarting Yoru…
        </p>
      ) : (
        restore.isError && <p className="py-3 text-xs text-red-300">{(restore.error as Error).message}</p>
      )}
    </>
  )
}

const ALERT_HINT: Record<PushState, string> = {
  on: 'A new episode shows on this device, even with Yoru closed.',
  off: 'A new episode shows on this device, even with Yoru closed.',
  denied: 'Blocked by the browser: allow notifications for this site, then turn this on.',
  insecure:
    'Shows while Yoru is open. With Yoru closed, alerts need its HTTPS address (Settings, Devices, Install as an app).',
  install: 'On an iPhone, add Yoru to the Home Screen first (Share, Add to Home Screen), then turn this on there.',
  unsupported: 'Shows while Yoru is open; this browser cannot get alerts with Yoru closed.',
}

function AlertsRow() {
  const [wanted, setWanted] = useState(desktopNotifyWanted())
  const state = useQuery({ queryKey: ['push-state'], queryFn: pushState, staleTime: Infinity })
  const qc = useQueryClient()
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const test = useMutation({ meta: { inline: true }, mutationFn: testPush })

  const toggle = async (next: boolean) => {
    setBusy(true)
    setError('')
    try {
      if (await setDeviceAlerts(next)) setWanted(next)
    } catch (e) {
      setWanted(desktopNotifyWanted())
      setError(next ? `Alerts show while Yoru is open, not with it closed: ${(e as Error).message}` : (e as Error).message)
    } finally {
      setBusy(false)
      void qc.invalidateQueries({ queryKey: ['push-state'] })
    }
  }

  if (!state.data) return <div aria-hidden className="min-h-16" />
  const pushed = state.data === 'on'
  const on = wanted && state.data !== 'denied' && state.data !== 'install'
  return (
    <Row label="Alerts on this device" hint={ALERT_HINT[state.data]} keywords="desktop push phone notifications closed">
      <div className="flex flex-wrap items-center justify-end gap-2">
        {on && pushed && (
          <Button
            size="sm"
            onClick={() => test.mutate(undefined, { onSuccess: () => window.setTimeout(() => test.reset(), 3000) })}
            disabled={test.isPending}
          >
            {test.isPending ? 'Sending…' : test.isSuccess ? 'Sent' : 'Send a test'}
          </Button>
        )}
        <Switch label="Alerts on this device" on={on} onChange={(v) => void toggle(v)} disabled={busy} />
        {(error || test.isError) && (
          <p className="basis-full text-right text-xs text-red-300">{error || (test.error as Error).message}</p>
        )}
        {busy && <span className="sr-only">Working…</span>}
      </div>
    </Row>
  )
}

function NotificationsTab() {
  const f = useFlag()
  if (f.loading) return <Skeleton className="h-40 w-full" />
  if (f.failed) return f.failed

  return (
    <Section title="Release notifications" hint="Checks for new episodes of anime you follow." keywords="alerts new episodes">
      <Row label="New episode alerts" keywords="enabled">
        <Switch on={f.get('notify.enabled')} onChange={(v) => f.set('notify.enabled', String(v))} />
      </Row>
      <AlertsRow />
      <Row label="Notify for">
        <ValueMenu
          value={f.value('notify.releases')}
          onChange={(v) => f.set('notify.releases', v)}
          options={[
            { value: 'sub', label: 'Subbed' },
            { value: 'dub', label: 'Dubbed' },
            { value: 'both', label: 'Both' },
          ]}
        />
      </Row>
    </Section>
  )
}

function DevicesTab() {
  return (
    <div className="space-y-4">
      <DevicesAccess />
      <ThisDeviceStreaming />
    </div>
  )
}

function DevicesAccess() {
  const qc = useQueryClient()
  const access = useAccess()
  const proxy = access.data?.host ? access.data.proxy : undefined

  const setNetwork = useMutation({
    meta: { inline: true },
    mutationFn: (lan: boolean) => api.post('/api/access/network', { lan }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['access'] }),
  })

  const host = !!access.data?.host
  const reachable = !!access.data?.reachable
  return (
    <>
      <Section
        title="Watch on your phone or TV"
        hint="Devices on your network get in only with this link."
        keywords="devices pair qr access remote"
      >
        {access.data?.canSwitch && (
          <Row
            label="Allow other devices"
            hint={setNetwork.isError ? (setNetwork.error as Error).message : `Listening on ${access.data.listening}`}
          >
            <Switch on={!!access.data.reachable} onChange={(v) => setNetwork.mutate(v)} />
          </Row>
        )}

        {access.isPending ? (
          <Skeleton className="my-3 h-40 w-full" />
        ) : access.isError ? (
          <p className="py-3 text-sm text-red-300">{(access.error as Error).message}</p>
        ) : !access.data?.reachable ? (
          <p className="py-3 text-sm text-base-400">
            {proxy ? 'Only this machine, and the proxy on it, can reach Yoru.' : 'Only this machine can reach Yoru right now.'}
          </p>
        ) : access.data.urls.length === 0 ? (
          <p className="py-3 text-sm text-base-300">
            This machine has no home-network address (not on Wi-Fi or Ethernet, or only on a VPN).
          </p>
        ) : (
          <div className="flex flex-wrap items-center gap-5 py-3">
            <img
              src={`/api/access/qr.svg?url=${encodeURIComponent(access.data.urls[0])}`}
              alt="Pairing QR code"
              className="size-40 rounded-lg bg-white p-2"
            />
            <div className="min-w-0 flex-1">
              <p className="mb-1 text-xs text-base-500">Scan, or open this on the device:</p>
              {access.data.urls.map((url) => (
                <div key={url} className="flex items-center gap-2">
                  <code className="min-w-0 truncate text-xs text-accent-300">{url}</code>
                  <CopyButton text={url} />
                </div>
              ))}
            </div>
          </div>
        )}
        {access.data?.reachable && access.data.urls.length > 0 && <PairDevice url={access.data.urls[0]} />}
        {proxy && <ProxyRow proxy={proxy} token={access.data?.token ?? ''} />}
      </Section>

      <Section title="Install" keywords="app pwa home screen">
        <InstallHere />
        {reachable && host && <InstallAsApp />}
      </Section>

      {host && (reachable || proxy) && (
        <Section title="Security" keywords="devices access approval firewall sign out">
          {reachable && <FirewallPanel />}
          <DeviceApproval />
          <RevokeDevices />
        </Section>
      )}
    </>
  )
}

function ThisDeviceStreaming() {
  const net = useNetwork()
  const knows = net.cellular !== null
  return (
    <Section title="This device" hint="Streaming here, away from the computer Yoru runs on." keywords="mobile data cellular quality wifi saver">
      <Row
        label="On mobile data"
        hint={`Ask first shows the episode's size before it plays.${knows ? '' : ' Applies whenever this device is away from home.'}`}
      >
        <ValueMenu value={net.onMobile} onChange={(v) => setOnMobile(v as OnMobile)} options={ON_MOBILE} />
      </Row>
      <Row
        label="Streaming quality"
        hint="Away from home, Auto lowers it when the connection can't keep up."
      >
        <ValueMenu value={net.quality} onChange={(v) => setDeviceQuality(v as Quality)} options={QUALITIES} />
      </Row>
    </Section>
  )
}

function ProxyRow({ proxy, token }: { proxy: NonNullable<AccessState['proxy']>; token: string }) {
  const link = `${proxy.site}/?token=${token}`
  return (
    <Row
      label="Behind a proxy"
      hint={`Devices also come through a proxy on this computer, last ${proxy.client ? `from ${proxy.client} ` : ''}${relativeTime(proxy.seen)}. Each opens ${proxy.site ? 'this link' : `the proxy's address with ?token=${token} added`} once to pair.`}
      stacked={!!proxy.site}
    >
      {proxy.site && (
        <div className="flex min-w-0 items-center gap-2">
          <code className="min-w-0 truncate text-xs text-accent-300">{link}</code>
          <CopyButton text={link} />
        </div>
      )}
    </Row>
  )
}

const HTTPS_INPUT = cx(inputClass, 'min-w-0 flex-1 basis-48')

interface HTTPSStatus {
  domain: string
  state: 'off' | 'working' | 'ready' | 'error'
  problem?: string
  expires?: number
  atHome?: boolean
}

function InstallHere() {
  const state = useInstall()
  const [said, setSaid] = useState('')
  return (
    <Row label="Install on this device" hint={said || (state === 'ready' ? 'Opens in its own window, with its own icon.' : INSTALL_HELP[state])}>
      {state === 'ready' && (
        <Button size="sm" onClick={() => void install().then((yes) => setSaid(yes ? 'Installed.' : 'Not installed; ask again any time.'))}>
          Install Yoru
        </Button>
      )}
    </Row>
  )
}

function InstallAsApp() {
  const qc = useQueryClient()
  const https = useQuery({
    queryKey: ['access-https'],
    queryFn: () => api.get<HTTPSStatus>('/api/access/https'),
    staleTime: 0,
    refetchInterval: (q) => (q.state.data?.state === 'working' ? 3000 : q.state.data?.state === 'error' ? 10_000 : false),
  })
  const [editing, setEditing] = useState(false)
  const [turningOff, setTurningOff] = useState(false)
  const [domain, setDomain] = useState('')
  const [token, setToken] = useState('')
  const save = useMutation({
    meta: { inline: true },
    mutationFn: (body: { domain: string; token: string }) => api.post<HTTPSStatus>('/api/access/https', body),
    onSuccess: (status) => {
      qc.setQueryData(['access-https'], status)
      setEditing(false)
      setTurningOff(false)
      setToken('')
    },
    onSettled: () => qc.invalidateQueries({ queryKey: ['access'] }),
  })
  const check = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<HTTPSStatus>('/api/access/https/check'),
    onSuccess: (status) => qc.setQueryData(['access-https'], status),
    onSettled: () => qc.invalidateQueries({ queryKey: ['access'] }),
  })
  const state = https.data?.state ?? 'off'
  const blocked = state === 'ready' && https.data?.atHome === false
  useEffect(() => {
    if (state === 'ready') void qc.invalidateQueries({ queryKey: ['access'] })
  }, [state, qc])

  const hint = save.isError
    ? (save.error as Error).message
    : check.isError
      ? (check.error as Error).message
      : blocked
        ? `Your router won't answer ${https.data?.domain} with this PC's address (DNS rebind protection), so phones on this network can't open it. Allow the name in the router's rebind exceptions, then check again. Until then the QR code uses the plain link.`
        : state === 'ready'
          ? `Ready at https://${https.data?.domain}. Open it on the phone and choose Install app.${
              https.data?.expires ? ` Renews itself; current certificate ends ${relativeTime(https.data.expires)}.` : ''
            }`
          : state === 'working'
            ? `Getting a certificate for ${https.data?.domain}. This takes a minute or two.`
            : state === 'error'
              ? `Could not get a certificate yet: ${https.data?.problem}. Yoru keeps trying.`
              : 'Phones install Yoru as an app only over HTTPS. Make a free name at duckdns.org and paste it and its token here.'

  return (
    <>
      <Row label="Install as an app on a phone" hint={hint}>
        {state === 'off' || editing ? null : turningOff ? (
          <div className="flex flex-wrap items-center justify-end gap-2">
            <ConfirmInline
              label={save.isPending ? 'Turning off…' : 'Turn off HTTPS'}
              note="Phones that installed Yoru as an app stop working until it is set up again"
              pending={save.isPending}
              onConfirm={() => save.mutate({ domain: '', token: '' })}
              onCancel={() => setTurningOff(false)}
            />
          </div>
        ) : (
          <div className="flex flex-wrap justify-end gap-2">
            {blocked && (
              <button onClick={() => check.mutate()} disabled={check.isPending} className={buttonClass('primary')}>
                {check.isPending ? 'Checking…' : 'Check again'}
              </button>
            )}
            <button
              onClick={() => {
                setDomain(https.data?.domain ?? '')
                setEditing(true)
              }}
              className={buttonClass()}
            >
              Change
            </button>
            <button onClick={() => setTurningOff(true)} className={buttonClass()}>
              Turn off
            </button>
          </div>
        )}
      </Row>
      {(state === 'off' || editing) && (
        <form
          className="flex flex-wrap items-center gap-2 py-2.5"
          onSubmit={(e) => {
            e.preventDefault()
            save.mutate({ domain, token })
          }}
        >
          <input
            value={domain}
            onChange={(e) => setDomain(e.target.value)}
            placeholder="myyoru.duckdns.org"
            aria-label="DuckDNS name"
            autoComplete="off"
            className={HTTPS_INPUT}
          />
          <input
            value={token}
            onChange={(e) => setToken(e.target.value)}
            placeholder={editing ? 'Token (blank keeps the saved one)' : 'Token from duckdns.org'}
            aria-label="DuckDNS token"
            {...SECRET}
            className={cx(HTTPS_INPUT, secretClass)}
          />
          <button type="submit" disabled={save.isPending || !domain.trim()} className={buttonClass('primary')}>
            Save
          </button>
          {editing && (
            <button type="button" onClick={() => setEditing(false)} className={buttonClass()}>
              Cancel
            </button>
          )}
        </form>
      )}
    </>
  )
}

function PairDevice({ url }: { url: string }) {
  const [code, setCode] = useState('')
  const pair = useMutation({
    meta: { inline: true },
    mutationFn: (typed: string) => api.post<{ paired: string }>('/api/pair', { code: typed }),
    onSuccess: () => setCode(''),
  })
  const address = new URL(url).origin
  const complete = code.replace(/[\s-]/g, '').length === 6
  return (
    <Row
      label="Pair a device"
      hint={
        pair.isError
          ? (pair.error as Error).message
          : pair.data
            ? `Paired ${pair.data.paired}.`
            : `On a TV or console, open ${address}: it shows a code to type here.`
      }
      keywords="pair code tv console remote link quick connect"
    >
      <form
        className="flex items-center gap-2"
        onSubmit={(e) => {
          e.preventDefault()
          pair.mutate(code)
        }}
      >
        <input
          value={code}
          onChange={(e) => setCode(e.target.value.toUpperCase())}
          placeholder="K7Q-2MX"
          aria-label="The code the device shows"
          maxLength={8}
          autoComplete="off"
          autoCapitalize="characters"
          spellCheck={false}
          className={cx(inputClass, 'w-28 font-mono tracking-widest uppercase')}
        />
        <button type="submit" disabled={!complete || pair.isPending} className={buttonClass('primary')}>
          {pair.isPending ? 'Pairing…' : 'Pair'}
        </button>
      </form>
    </Row>
  )
}

const APPROVAL_MODES: ReadonlyArray<{ value: ApprovalMode; label: string }> = [
  { value: 'off', label: 'Off' },
  { value: 'once', label: 'Once' },
  { value: 'always', label: 'Every time' },
]

function DeviceApproval() {
  const qc = useQueryClient()
  const devices = useAccessDevices(true)
  const decide = useDecideDevice()
  const [removing, setRemoving] = useState<string | null>(null)
  const setMode = useMutation({
    meta: { inline: true },
    mutationFn: (mode: ApprovalMode) => api.post('/api/access/approval', { mode }),
    onSettled: () => qc.invalidateQueries({ queryKey: ['access-devices'] }),
  })
  const mode = devices.data?.mode ?? 'off'
  const hint =
    mode === 'off'
      ? 'Any device with the link gets in.'
      : mode === 'once'
        ? 'A new device waits until you accept it here, then is remembered.'
        : `A device waits until you accept it, and asks again after ${devices.data?.idleMinutes ?? 30} minutes away or a restart.`

  return (
    <>
      <Row label="Ask before letting a device in" hint={hint}>
        <div className="flex flex-col items-end gap-1">
          <Segmented options={APPROVAL_MODES} value={mode} onChange={(m) => setMode.mutate(m)} size="sm" />
          {setMode.isError && (
            <p className="flex items-center gap-2 text-xs text-red-300">
              {(setMode.error as Error).message}
              <Button size="sm" onClick={() => setMode.mutate(setMode.variables!)}>
                Retry
              </Button>
            </p>
          )}
        </div>
      </Row>
      {(devices.data?.devices ?? []).map((d) => (
        <Row
          key={d.id}
          label={d.name}
          hint={
            decide.isError && decide.variables?.id === d.id
              ? (decide.error as Error).message
              : `${d.addr || 'through a proxy'} · ${DEVICE_STATUS[d.status]} · asked ${relativeTime(d.requestedAt)}`
          }
        >
          <div className="flex flex-wrap justify-end gap-2">
            {d.status !== 'approved' && d.status !== 'lapsed' && (
              <button
                onClick={() => decide.mutate({ id: d.id, status: 'approved' })}
                disabled={decide.isPending}
                className={buttonClass(d.status === 'pending' ? 'primary' : undefined)}
              >
                Accept
              </button>
            )}
            {d.status === 'pending' && (
              <button
                onClick={() => decide.mutate({ id: d.id, status: 'denied' })}
                disabled={decide.isPending}
                className={buttonClass()}
              >
                Decline
              </button>
            )}
            {removing === d.id ? (
              <ConfirmInline
                label="Remove"
                onConfirm={() => decide.mutate({ id: d.id, status: 'removed' }, { onSettled: () => setRemoving(null) })}
                onCancel={() => setRemoving(null)}
                pending={decide.isPending}
              />
            ) : (
              <button onClick={() => setRemoving(d.id)} disabled={decide.isPending} className={buttonClass()}>
                Remove
              </button>
            )}
          </div>
        </Row>
      ))}
    </>
  )
}

const DEVICE_STATUS: Record<AccessDevice['status'], string> = {
  pending: 'waiting for you',
  approved: 'accepted',
  denied: 'declined',
  lapsed: 'accepted, will ask again',
}

function CopyButton({ text }: { text: string }) {
  const { label, copy } = useCopy()
  return (
    <button
      onClick={() => void copy(text)}
      className="shrink-0 rounded px-1.5 py-0.5 text-xs text-base-400 hover:bg-base-800 hover:text-white"
    >
      {label}
    </button>
  )
}

function RevokeDevices() {
  const qc = useQueryClient()
  const [confirming, setConfirming] = useState(false)
  const rotate = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post('/api/access/rotate'),
    onSuccess: () => {
      setConfirming(false)
      void qc.invalidateQueries({ queryKey: ['access'] })
    },
  })
  return (
    <Row
      label="Paired devices"
      hint={
        rotate.isSuccess
          ? 'Every device was signed out. Scan the new code to pair again.'
          : rotate.isError
            ? (rotate.error as Error).message
            : 'Sign out every phone and TV that has the link.'
      }
    >
      {confirming ? (
        <div className="flex gap-2">
          <ConfirmInline
            label="Sign them out"
            onConfirm={() => rotate.mutate()}
            onCancel={() => setConfirming(false)}
            pending={rotate.isPending}
          />
        </div>
      ) : (
        <button
          onClick={() => setConfirming(true)}
          className={buttonClass()}
        >
          Sign out all devices
        </button>
      )}
    </Row>
  )
}

interface FirewallState {
  status: {
    supported: boolean
    networks: { name: string; interface: string; category: string }[]
    firewall?: string
    hint?: string
    command?: string
  }
  reachable: boolean
  blocked: boolean
  public: boolean
}

function FirewallPanel() {
  const qc = useQueryClient()
  const [alsoPublic, setAlsoPublic] = useState(false)
  const shown = useShownBySearch('firewall network devices phone windows')
  const fw = useQuery({
    queryKey: ['firewall'],
    queryFn: ({ signal }) => api.get<FirewallState>('/api/access/firewall', signal),
    refetchOnWindowFocus: true,
    enabled: shown,
  })
  const allow = useMutation({
    meta: { inline: true },
    mutationFn: () => api.post<FirewallState>('/api/access/firewall', { public: alsoPublic }),
    onSuccess: (data) => qc.setQueryData(['firewall'], data),
  })
  const openSettings = useMutation({ mutationFn: () => api.post('/api/access/network-settings') })

  if (!shown) return null
  if (fw.isPending) return <Skeleton className="my-3 h-16 w-full" />
  if (fw.isError || !fw.data) return null
  const { status, reachable, blocked } = fw.data
  const publicNets = status.networks.filter((n) => n.category === 'Public')

  if (!status.supported) {
    if (!status.firewall) return null
    return (
      <div className="my-3 rounded-md border border-base-800 bg-base-950/60 p-3 text-sm">
        <p className="text-base-200">{status.hint}</p>
        {status.command && (
          <code className="mt-2 block rounded bg-base-900 px-2 py-1.5 text-xs break-all text-accent-300 select-all">
            {status.command}
          </code>
        )}
      </div>
    )
  }

  return (
    <div
      className={cx(
        'my-3 space-y-2.5 rounded-md border p-3 text-sm',
        reachable ? 'border-accent-500/30 bg-accent-500/5' : 'border-recap/40 bg-recap/10',
      )}
    >
      {reachable ? (
        <p className="text-base-200">
          ✓ Windows Firewall lets devices on {status.networks.map((n) => n.name).join(', ')} connect.
        </p>
      ) : blocked ? (
        <p className="text-base-100">
          Windows Firewall is blocking Yoru, probably from an earlier Cancel on its prompt. Allowing it
          fixes that.
        </p>
      ) : publicNets.length > 0 ? (
        <p className="text-base-100">
          Windows calls <strong>{publicNets.map((n) => n.name).join(', ')}</strong> a Public network and
          keeps other devices out. If it's your home Wi-Fi, set it to <strong>Private</strong>, then allow
          Yoru below.
        </p>
      ) : (
        <p className="text-base-100">Windows Firewall isn't letting other devices reach Yoru yet.</p>
      )}

      {!reachable && (
        <div className="flex flex-wrap items-center gap-2">
          {publicNets.length > 0 && (
            <button
              onClick={() => openSettings.mutate()}
              className={buttonClass('secondary', 'sm')}
            >
              Open network settings
            </button>
          )}
          <button
            onClick={() => allow.mutate()}
            disabled={allow.isPending}
            className={buttonClass('primary', 'sm')}
          >
            {allow.isPending ? 'Waiting for Windows…' : 'Allow through Windows Firewall'}
          </button>
          <button
            onClick={() => void fw.refetch()}
            disabled={fw.isFetching}
            className={buttonClass('ghost', 'sm')}
          >
            {fw.isFetching ? 'Checking…' : 'Check again'}
          </button>
        </div>
      )}
      {!reachable && publicNets.length > 0 && (
        <div className="flex min-h-11 items-center justify-between gap-3">
          <span className="min-w-0">
            <span className="block text-xs text-base-200">Also allow on Public networks</span>
            <span className="block text-xs text-base-500">Cafés and hotels. The link's token still keeps strangers out.</span>
          </span>
          <Switch on={alsoPublic} onChange={setAlsoPublic} aria-label="Also allow on Public networks" />
        </div>
      )}
      {allow.isError && <p className="text-xs text-red-300">{(allow.error as Error).message}</p>}
      <p className="text-xs text-base-500">
        Windows will ask for permission. The rule only admits devices on the same local network. Still
        can't connect? Guest networks and routers with "client isolation" keep devices apart.
      </p>
    </div>
  )
}

function AboutTab() {
  const qc = useQueryClient()
  const f = useFlag()
  const host = useAccess().data?.host !== false
  const status = useUpdateStatus()
  const { check, download } = useUpdateActions()
  const { choose, checking, ask, close, restart } = useRestartToUpdate()

  const s = status.data

  if (status.isPending) return <Skeleton className="h-40 w-full" />

  if (!s) {
    return (
      <Section title="Yoru">
        <p className="py-3 text-sm text-red-300">{(status.error as Error | null)?.message ?? 'Could not read the version.'}</p>
      </Section>
    )
  }
  if (s.fixed) {
    return (
      <div className="space-y-4">
        <Section title="Yoru" hint="Development build: updates aren't checked.">
          <p className="py-3 text-sm text-base-400">Built from source.</p>
          <Row
            label="Update automatically"
            hint="A copy built from source doesn't update. Released versions do."
            keywords="auto update automatic install upgrade download restart"
          >
            <Switch on={false} disabled onChange={() => {}} />
          </Row>
          {host && <SetupGuideRow />}
        </Section>
        <LogSection />
        <ComponentsSection />
        <JobsSection />
        <CreditsSection />
      </div>
    )
  }

  const busy = updateMoving(s.stage)
  const staged = s.stage === 'ready' || s.stage === 'restarting'
  const percent = updatePercent(s)
  const pendingNotes: Notes[] = s.pending?.length
    ? s.pending
    : s.latest?.notes
      ? [{ version: s.latest.version, notes: s.latest.notes }]
      : []

  const line = (() => {
    switch (s.stage) {
      case 'downloading':
        return s.total > 0 ? `Downloading… ${percent}%` : 'Downloading…'
      case 'verifying':
        return 'Verifying…'
      case 'ready':
        return `${s.staged || s.latest?.version} is downloaded. Restart to finish.`
      case 'restarting':
        return 'Restarting into the new version…'
      case 'failed':
        return s.error ?? 'Update failed'
      default:
        if (s.checkError) return `Could not check: ${s.checkError}`
        if (s.available && s.latest) return `${s.latest.version} is available`
        if (s.checkedAt) return 'Up to date'
        return 'Not checked yet'
    }
  })()

  return (
    <div className="space-y-4">
      <Section title={`Yoru ${s.current}`} hint="Updates replace only the app. Downloads, settings and history stay.">
        <Row label={line} hint={s.checkedAt ? `Checked ${relativeTime(Date.parse(s.checkedAt) / 1000)}` : undefined}>
          <div className="flex flex-wrap justify-end gap-2">
            <button
              onClick={() => check.mutate()}
              disabled={busy || check.isPending}
              className={buttonClass()}
            >
              {check.isPending ? 'Checking…' : 'Check now'}
            </button>
            {s.available && host && staged && (
              <button
                onClick={() => void choose()}
                disabled={checking || restart.isPending || s.stage === 'restarting'}
                className={buttonClass('primary')}
              >
                {s.stage === 'restarting' ? 'Restarting…' : 'Restart to update'}
              </button>
            )}
            {s.available && host && !staged && (
              <button
                onClick={() => download.mutate()}
                disabled={busy || download.isPending}
                className={buttonClass('primary')}
              >
                {busy ? 'Downloading…' : s.stage === 'failed' ? 'Try again' : `Download ${s.latest?.version}`}
              </button>
            )}
          </div>
        </Row>
        <Row
          label="Update automatically"
          hint={host ? 'Downloads new versions by itself. You choose when to restart.' : 'Changed on the computer Yoru runs on.'}
          keywords="auto update automatic install upgrade download restart"
        >
          <Switch
            on={f.get('update.auto')}
            disabled={!host}
            onChange={(v) => {
              f.set('update.auto', String(v), () => void qc.invalidateQueries({ queryKey: ['update'] }))
            }}
          />
        </Row>
        {host && <SetupGuideRow />}
        {s.stage === 'downloading' && s.total > 0 && <ProgressBar value={percent} className="my-3" />}
        {(download.isError || restart.isError) && (
          <p className="py-3 text-xs text-red-300">{((download.error ?? restart.error) as Error).message}</p>
        )}
        {ask && <UpdateRestartDialog busy={ask} version={s.staged || s.latest?.version || ''} onClose={close} />}
        {s.available && pendingNotes.length > 0 && (
          <div className="space-y-2 py-3">
            <p className="text-xs text-base-400">
              {pendingNotes.length > 1 ? `What the update brings: ${pendingNotes.length} releases since yours` : 'What the update brings'}
            </p>
            <ReleaseNotesList notes={pendingNotes} />
          </div>
        )}
      </Section>

      {(s.whatsNew ?? []).some((n) => n.notes.trim()) && (
        <Section title={s.updatedFrom ? `What's new since ${s.updatedFrom}` : `What's new in ${s.current}`}>
          <div className="py-3">
            <ReleaseNotesList notes={s.whatsNew!} />
          </div>
        </Section>
      )}

      <LogSection />
      <ComponentsSection />
      <JobsSection />
      <CreditsSection />
    </div>
  )
}

function SetupGuideRow() {
  return (
    <Row label="Setup guide" hint="The first-run steps, to go through again." keywords="onboarding setup welcome first run guide">
      <Link to="/setup" className={buttonClass()}>
        Open
      </Link>
    </Row>
  )
}

const SOURCES: ReadonlyArray<{ name: string; gives: string; site?: string }> = [
  { name: 'AniList', gives: 'Show details, lists and schedules' },
  { name: 'MyAnimeList, through Tenrai', gives: 'Missing English episode titles, filler and recap flags, cast and staff' },
  { name: 'TheTVDB and AniDB, through ani.zip', gives: 'Episode titles, numbering and pictures', site: 'https://thetvdb.com' },
  { name: 'AniSkip', gives: 'Opening and ending times' },
  { name: 'SeaDex', gives: 'The best release of a show' },
  { name: 'TRaSH Guides', gives: 'Release group grades (MIT License)' },
  { name: 'AniFiller and Anime Filler List', gives: 'Filler episodes' },
  { name: "manami-project's anime-offline-database", gives: 'Anime names and the links between sites (Open Database License)' },
  { name: "nattadasu's animeApi", gives: 'The links between sites' },
]

function CreditsSection() {
  return (
    <Section
      title="Data"
      hint="Where Yoru's anime information comes from. Yoru isn't affiliated with any of them."
      keywords="credits license sources"
    >
      {SOURCES.map((s) => (
        <Row key={s.name} label={s.name} hint={s.gives}>
          {s.site && (
            <a href={s.site} target="_blank" rel="noopener noreferrer" className="text-sm text-accent-300 hover:underline">
              {new URL(s.site).host}
            </a>
          )}
        </Row>
      ))}
    </Section>
  )
}

function LogSection() {
  const access = useAccess()
  const [copied, setCopied] = useState<'' | 'copied' | 'failed'>('')
  const row = useRef<HTMLDivElement>(null)
  const folder = useMutation({ meta: { inline: true }, mutationFn: () => api.post('/api/log/folder') })
  if (!access.data?.host) return null

  const copy = async () => {
    try {
      const res = await fetch('/api/log', { cache: 'no-store' })
      if (!res.ok) throw new Error(`HTTP ${res.status}`)
      setCopied((await copyText(await res.text(), row.current ?? undefined)) ? 'copied' : 'failed')
    } catch {
      setCopied('failed')
    }
  }
  return (
    <Section
      title="Log"
      hint="What Yoru did this run and the last one. Send it when something goes wrong; it names your shows and files."
      keywords="logs debug report bug copy save send"
    >
      <Row label="Yoru's log">
        <div ref={row} className="flex flex-wrap justify-end gap-2">
          <button onClick={() => void copy()} className={buttonClass()}>
            {copied === 'copied' ? 'Copied' : 'Copy log'}
          </button>
          <a href="/api/log?download=1" download className={buttonClass()}>
            Save log
          </a>
          <button onClick={() => folder.mutate()} disabled={folder.isPending} className={buttonClass()}>
            Show in folder
          </button>
        </div>
      </Row>
      {copied === 'failed' && <p className="py-3 text-xs text-red-300">Couldn't copy the log; Save log keeps it as a file.</p>}
      {folder.isError && <p className="py-3 text-xs text-red-300">{(folder.error as Error).message}</p>}
    </Section>
  )
}

function WhereSection() {
  const setup = useSetup()
  if (!setup.data) return null
  return (
    <Section title="Where things go" hint="Folders Yoru reads and writes." keywords="folder path data cache location move">
      <WhereThingsGo setup={setup.data} />
    </Section>
  )
}

function ComponentsSection() {
  const qc = useQueryClient()
  const setup = useSetup({
    refetchInterval: (q) =>
      (q.state.data?.progress ?? []).some((p) => p.stage !== 'done' && p.stage !== 'failed')
        ? 1000
        : false,
  })

  const install = useMutation({
    meta: { inline: true },
    mutationFn: (name: string) => api.post(`/api/setup/install/${name}`),
    onSuccess: () => qc.invalidateQueries({ queryKey: ['setup'] }),
  })

  if (setup.isPending || setup.isError || !setup.data) return null
  const components = setup.data.components ?? []
  const progressFor = (name: string) =>
    (setup.data.progress ?? []).find((p) => p.component === name)

  return (
    <Section
      title="Programs Yoru uses"
      hint="Downloaded on demand. Installing one takes effect straight away."
      keywords="ffmpeg mpv components install"
    >
      {components.map((c) => {
        const progress = progressFor(c.name)
        return (
          <Row
            key={c.name}
            label={c.label}
            hint={
              c.problem ??
              (c.present
                ? `${c.system ? 'On this system' : 'Installed'}${c.version ? ` · ${c.version}` : ''}`
                : `${c.size}${c.required ? ' · required' : ' · optional'}`)
            }
          >
            {c.present && progress?.stage !== 'failed' && (!c.latest || c.latest === c.version) ? (
              <span className="text-sm text-emerald-300">✓</span>
            ) : (
              <ComponentState
                progress={progress}
                present={c.present}
                manual={c.manual}
                version={c.version}
                latest={c.latest}
                onInstall={() => install.mutate(c.name)}
                pending={install.isPending && install.variables === c.name}
                requestError={
                  install.isError && install.variables === c.name ? (install.error as Error).message : undefined
                }
              />
            )}
          </Row>
        )
      })}
      {setup.data.encoder && (
        <ConvertingRow encoder={setup.data.encoder} toneMapper={setup.data.toneMapper ?? ''} formats={setup.data.formats ?? []} />
      )}
    </Section>
  )
}

function ConvertingRow({ encoder, toneMapper, formats }: { encoder: string; toneMapper: string; formats: string[] }) {
  const software = encoder === 'libx264'
  const hdr = { libplacebo: 'on the graphics card', zscale: 'on the processor' }[toneMapper]
  const newer = formats.map((f) => (f === 'av1' ? 'AV1' : 'HEVC')).join(' or ')
  return (
    <Row
      label="Converting"
      keywords="encoder gpu hdr"
      hint={[
        software
          ? 'No graphics card encoder works here, so the processor converts: slower, and seeking waits longer.'
          : newer
            ? `On the graphics card, in ${newer} for devices that play it: a sharper picture for the same data.`
            : 'On the graphics card.',
        hdr ? `HDR is tone-mapped ${hdr}.` : "HDR can't be tone-mapped with this ffmpeg.",
      ].join(' ')}
    >
      <span className="text-sm text-base-300">{ENCODERS[encoder] ?? encoder}</span>
    </Row>
  )
}

const JOB_NAMES: Record<string, string> = {
  'cache-sweep': 'Cache clean-up',
  'readied-sweep': 'Unplayed next episodes clean-up',
  'anilist-sync': 'AniList sync',
  'mal-sync': 'MyAnimeList sync',
  'release-watch': 'New episode check',
  'filler-data': 'Filler lists',
  seadex: 'SeaDex picks',
  'group-tiers': 'Release group ratings',
  'update-check': 'Update check',
  corpus: 'Anime title list',
  'library-scan': 'Local folder scan',
  'airing-refresh': 'Airing times',
}

function everyLabel(every: string): string {
  const part = (unit: string) => Number(new RegExp(`([\\d.]+)${unit}`).exec(every)?.[1] ?? 0)
  const seconds = part('h') * 3600 + part('m(?!s)') * 60 + part('(?<!m)s')
  if (!seconds) return `every ${every}`
  if (seconds % 86400 === 0) return seconds === 86400 ? 'daily' : `every ${seconds / 86400} days`
  if (seconds % 3600 === 0) return seconds === 3600 ? 'hourly' : `every ${seconds / 3600} hours`
  if (seconds >= 60) return `every ${Math.round(seconds / 60)} min`
  return `every ${seconds} s`
}

function JobsSection() {
  const shown = useShownBySearch('Background jobs', 'Syncing, release checks and data mirrors.', 'tasks schedule sync')
  const jobs = useQuery({
    queryKey: ['jobs'],
    queryFn: () => api.get<{ jobs: Array<Record<string, unknown>> }>('/api/jobs'),
    refetchInterval: 10_000,
    enabled: shown,
  })
  const qc = useQueryClient()
  const run = useMutation({
    meta: { inline: true },
    mutationFn: (name: string) => api.post(`/api/jobs/${name}`),
    onSettled: () => qc.invalidateQueries({ queryKey: ['jobs'] }),
  })
  const busy = run.error instanceof ApiError && run.error.status === 409 ? run.variables : undefined
  const failed = run.isError && busy === undefined ? run.variables : undefined

  return (
    <Section title="Background jobs" hint="Syncing, release checks and data mirrors." keywords="tasks schedule sync">
      {!shown ? null : jobs.isPending ? (
        <Skeleton className="my-3 h-40 w-full" />
      ) : (
        jobs.data?.jobs?.map((job) => {
          const name = String(job.name)
          const note =
            busy === name && !job.running
              ? 'Already running.'
              : failed === name
                ? `Didn't start: ${(run.error as Error).message}`
                : job.lastError
                  ? String(job.lastError)
                  : ''
          return (
            <Row
              key={name}
              label={JOB_NAMES[name] ?? name}
              keywords={name}
              hint={[
                `${everyLabel(String(job.every))} · ${String(job.runs)} runs${Number(job.failures) > 0 ? ` · ${String(job.failures)} failed` : ''}`,
                note,
              ]
                .filter(Boolean)
                .join(' · ')}
            >
              <Button size="sm" onClick={() => run.mutate(name)} disabled={Boolean(job.running)}>
                {job.running ? 'Running' : 'Run'}
              </Button>
            </Row>
          )
        })
      )}
    </Section>
  )
}
