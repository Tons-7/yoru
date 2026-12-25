import { lazy, Suspense, useCallback, useEffect, useEffectEvent, useRef, useState, useSyncExternalStore, type RefObject } from 'react'
import {
  Link,
  NavigationType,
  NavLink,
  Outlet,
  useLocation,
  useMatch,
  useNavigate,
  useNavigationType,
} from 'react-router-dom'
import { catalogueSource, LIST_STATUSES } from '../lib/api'
import { cx } from '../lib/format'
import { useAccess, useLibraryCounts, useSetup } from '../lib/queries'
import { BottomTabs } from './BottomTabs'
import { ScrollButtons } from './ScrollButtons'
import { install, useInstall } from '../lib/install'
import { ErrorBoundary } from './ErrorBoundary'
import { Unpaired } from './Unpaired'
import { AccessRequests } from './AccessRequests'
import { DownloadsPanel } from './DownloadsPanel'
import { ExitDialog } from './ExitDialog'
import { useExitCheck, type ExitStops } from './exit'
import { SHOW_SHORTCUTS } from './keys'
import { NotificationPanel } from './NotificationPanel'
import {
  historyIndex,
  isTabPage,
  keepTrail,
  pageName,
  parentOf,
  placeOf,
  roomyPage,
  settingsCategory,
  studioName,
  topIfHere,
  trail,
  type Parent,
  type Place,
} from './places'
import { SearchBox } from './SearchBox'
import { Shortcuts } from './Shortcuts'
import { SavedCopyNotice } from './SavedCopyNotice'
import { UnreachableNotice } from './UnreachableNotice'
import { CatalogueStatus } from './CatalogueStatus'
import { UpdateButton, UpdateRestarting } from './UpdateButton'
import { useUpdateOffered } from '../lib/update'
import { menuItems, useDismiss, useMediaQuery, useSidewaysPhone, walkMenu } from '../lib/hooks'
import { useNewSettings } from '../lib/whatsNew'
import { WhatsNew } from './WhatsNew'
import { playingNow, unminimize, useFloating, usePlayingNow } from '../lib/miniplayer'
import { reach } from '../lib/reach'
import { RoomProvider } from './RoomProvider'
import { RoomBubble } from './RoomBubble'
import { useFocus } from '../lib/focus'
import { Centered, Spinner } from './ui'
import { useAccount, useDeviceLine, useNoLine, usePcLine, useTitleLanguage, type DownloadsLine } from './you'
import { Avatar, Chevron, MiniRing } from './YouBits'

const BAR = 52

export function Layout() {
  return (
    <RoomProvider>
      <Shell />
    </RoomProvider>
  )
}

function Shell() {
  const fullBleed = useMatch('/watch/:animeId/:episode') !== null
  const wide = useMediaQuery('(min-width: 40rem)')
  const sideways = useSidewaysPhone()
  const focus = useFocus()
  const { pathname, search } = useLocation()
  const guide = pathname === '/setup'
  const backBar = !wide && !fullBleed && !guide && !isTabPage(pathname, search)

  const onSaved = pathname.startsWith('/saved/')
  const pageKey = fullBleed ? 'watch' : onSaved ? 'saved-episode' : pathname

  const navigation = useNavigationType()
  const arrive = useEffectEvent(() => {
    if (navigation !== NavigationType.Pop) window.scrollTo(0, 0)
  })
  useEffect(() => arrive(), [pathname])

  useTrail()

  const main = useRef<HTMLElement>(null)
  const player = useRef<HTMLDivElement>(null)
  const [arrived, setArrived] = useState('')
  const category = settingsCategory(pathname, search)
  const page = `${pageKey} ${(!wide && category) || ''}`
  const episode = fullBleed || onSaved ? pathname : ''
  const landed = useRef('')
  useEffect(() => {
    const first = !landed.current
    const nextEpisode = landed.current === page
    landed.current = page
    if (first) return
    let watcher: MutationObserver | undefined
    let giveUp = 0
    const timer = window.setTimeout(() => {
      const root = fullBleed ? player.current : main.current
      const busy = document.activeElement?.closest('input, textarea, select, [contenteditable], [role=dialog], [role=menu], [aria-haspopup][aria-expanded=true]')
      if (!root || (busy && !nextEpisode)) return
      const heading = () => {
        const h1 = root.querySelector<HTMLElement>('h1')
        const text = h1?.textContent?.trim()
        return h1 && text ? { h1, text } : null
      }
      const land = (el: HTMLElement) => {
        el.tabIndex = -1
        el.focus({ preventScroll: true })
      }
      const found = heading()
      if (!nextEpisode || document.activeElement === document.body) land(fullBleed || !found ? root : found.h1)
      if (found) {
        setArrived(found.text)
        return
      }
      if (document.title !== 'Yoru') setArrived(document.title)
      watcher = new MutationObserver(() => {
        const late = heading()
        if (!late) return
        watcher?.disconnect()
        setArrived(late.text)
        if (!fullBleed && (document.activeElement === root || document.activeElement === document.body)) land(late.h1)
      })
      watcher.observe(root, { childList: true, subtree: true, characterData: true })
      giveUp = window.setTimeout(() => watcher?.disconnect(), 10_000)
    }, 150)
    return () => {
      window.clearTimeout(timer)
      window.clearTimeout(giveUp)
      watcher?.disconnect()
    }
  }, [page, fullBleed, episode])

  const setup = useSetup()
  const navigate = useNavigate()
  const nudged = useRef(false)
  const hostHere = useAccess().data?.host === true
  useEffect(() => {
    if (pathname === '/setup') nudged.current = true
    if (nudged.current || !setup.data || !hostHere) return
    nudged.current = true
    if (setup.data.ready && (setup.data.indexers > 0 || setup.data.libraryPaths.length > 0)) return
    navigate('/setup', { replace: true })
  }, [setup.data, hostHere, pathname, navigate])

  const heading = usePageHeading(main, pageKey, backBar)
  const studio = studioName(pathname, search)
  const title = studio ?? (heading.text || category || pageName(pathname, search) || '')
  const titleShown = !!studio || !!category || !heading.text || heading.hidden || heading.away
  useEffect(() => {
    if (!title || document.title !== 'Yoru') return
    document.title = `${title} · Yoru`
    return () => {
      document.title = 'Yoru'
    }
  }, [title])

  return (
    <div className="min-h-dvh">
      <a
        href="#main"
        onClick={(e) => {
          e.preventDefault()
          ;(fullBleed ? player : main).current?.focus()
        }}
        className="sr-only z-60 rounded-lg bg-accent-500 px-3 py-2 text-sm font-medium text-on-accent focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        Skip to content
      </a>
      <p role="status" className="sr-only">
        {arrived}
      </p>
      {!focus && !guide && (
        <Header
          wide={wide}
          bare={fullBleed && (!wide || sideways)}
          back={backBar ? { parent: parentOf(pathname, search), title, shown: titleShown, tall: !!studio } : null}
        />
      )}
      {focus && (
        <div hidden>
          <NotificationPanel />
        </div>
      )}
      <Unpaired />
      <AccessRequests />
      {!guide && <Shortcuts />}
      <WhatsNewWhenIdle hold={fullBleed || guide || onSaved} />
      <div ref={player} tabIndex={fullBleed ? -1 : undefined} className="outline-none">
        <DockedWatch />
      </div>
      <main
        ref={main}
        key={pageKey}
        id="main"
        tabIndex={-1}
        className={cx(
          'mx-auto w-full animate-enter outline-none',
          guide ? '' : fullBleed ? 'pb-8' : 'max-w-[1600px] px-4 pt-4 pb-16 sm:pr-[max(1.5rem,env(safe-area-inset-right))] sm:pl-[max(1.5rem,env(safe-area-inset-left))]',
          !fullBleed && !guide && roomyPage(pathname, search) && 'min-[1800px]:max-w-[2400px] min-[1800px]:px-12',
          !fullBleed && !guide && 'max-sm:pb-[calc(5rem+env(safe-area-inset-bottom))]',
          backBar && '[&_h1.page-title]:sr-only',
        )}
      >
        <ErrorBoundary key={pageKey} resetKey={pathname + search}>
          <Outlet />
        </ErrorBoundary>
      </main>
      {!wide && !focus && !fullBleed && !guide && <BottomTabs />}
      {!focus && !guide && <ScrollButtons />}
      <RoomBubble hidden={focus} />
      <UpdateRestarting />
    </div>
  )
}

function WhatsNewWhenIdle({ hold }: { hold: boolean }) {
  const playing = usePlayingNow()
  const floating = useFloating()
  return <WhatsNew hold={hold || playing || floating} />
}

function useTrail() {
  const { pathname, search } = useLocation()
  useEffect(() => keepTrail(pathname + search), [pathname, search])
}

function isParent(entry: string | undefined, to: string) {
  if (!entry) return false
  const [path, qs = ''] = entry.split('?')
  return path === to && (to !== '/settings' || !new URLSearchParams(qs).has('tab'))
}

function usePageHeading(main: RefObject<HTMLElement | null>, pageKey: string, on: boolean) {
  const [found, setFound] = useState<{ el: HTMLElement | null; text: string; hidden: boolean }>({
    el: null,
    text: '',
    hidden: false,
  })
  const [away, setAway] = useState(false)

  useEffect(() => {
    const root = main.current
    if (!on || !root) return
    const read = () => {
      const el = root.querySelector<HTMLElement>('h1')
      const text = el?.textContent?.trim() ?? ''
      const hidden = !!el && (el.classList.contains('page-title') || el.offsetWidth <= 1)
      setFound((prev) => (prev.el === el && prev.text === text && prev.hidden === hidden ? prev : { el, text, hidden }))
    }
    read()
    let frame = 0
    const watcher = new MutationObserver(() => {
      if (frame) return
      frame = requestAnimationFrame(() => {
        frame = 0
        read()
      })
    })
    watcher.observe(root, { childList: true, subtree: true, characterData: true })
    return () => {
      watcher.disconnect()
      cancelAnimationFrame(frame)
      setFound({ el: null, text: '', hidden: false })
    }
  }, [main, pageKey, on])

  useEffect(() => {
    const el = found.el
    if (!el) return
    const watcher = new IntersectionObserver(
      ([entry]) => setAway(!entry.isIntersecting && entry.boundingClientRect.top < BAR),
      { rootMargin: `-${BAR}px 0px 0px 0px` },
    )
    watcher.observe(el)
    return () => {
      watcher.disconnect()
      setAway(false)
    }
  }, [found.el])

  return { text: on ? found.text : '', hidden: found.hidden, away }
}

const Watch = lazy(() => import('../pages/Watch').then((m) => ({ default: m.Watch })))

type WatchTarget = { animeId: string; episode: string }
const watchPath = /^\/watch\/(-?\d+)\/(\d+)/

function DockedWatch() {
  const match = useMatch('/watch/:animeId/:episode')
  const page = match ? { animeId: match.params.animeId!, episode: match.params.episode! } : null
  const onSaved = useMatch('/saved/:key') !== null
  const [shown, setShown] = useState<WatchTarget | null>(null)
  const [docked, setDocked] = useState<WatchTarget | null>(null)
  const back = useNavigationType() === NavigationType.Pop
  const navigate = useNavigate()
  const movedOn =
    page && !shown && back && docked && docked.animeId === page.animeId && docked.episode !== page.episode
      ? `/watch/${docked.animeId}/${docked.episode}`
      : null
  useEffect(() => {
    if (movedOn) void navigate(movedOn, { replace: true })
  }, [movedOn, navigate])
  if (!movedOn && page && (page.animeId !== shown?.animeId || page.episode !== shown?.episode)) {
    setShown(page)
    if (docked) setDocked(null)
  } else if (!page && shown) {
    setShown(null)
    setDocked(playingNow() ? shown : null)
  } else if (onSaved && docked) {
    setDocked(null)
  }
  useEffect(() => {
    if (onSaved) unminimize()
  }, [onSaved])
  const target = movedOn ? docked : (page ?? docked)
  if (!target) return null
  return (
    <ErrorBoundary resetKey={`${target.animeId}-${target.episode}`}>
      <Suspense fallback={page ? <Centered><Spinner className="size-8" /></Centered> : null}>
        <Watch
          animeId={target.animeId}
          episode={target.episode}
          mini={!page}
          onGo={(path) => {
            const m = watchPath.exec(path)
            if (m) setDocked({ animeId: m[1], episode: m[2] })
          }}
          onClose={() => {
            unminimize()
            setDocked(null)
          }}
        />
      </Suspense>
    </ErrorBoundary>
  )
}

interface Back {
  parent: Parent
  title: string
  shown: boolean
  tall: boolean
}

function Header({ wide, back, bare }: { wide: boolean; back: Back | null; bare: boolean }) {
  const [scrolled, setScrolled] = useState(false)
  const [tucked, setTucked] = useState(false)
  const gone = useSyncExternalStore(reach.subscribe, reach.gone)
  const savedCopy = useSyncExternalStore(catalogueSource.subscribe, catalogueSource.savedAt) != null
  const hides = !wide && !back && !bare
  const hidden = tucked && !gone
  const header = useRef<HTMLElement>(null)

  useEffect(() => {
    let last = window.scrollY
    const onScroll = () => {
      const y = window.scrollY
      setScrolled(y > 8)
      if (!hides || y < 48) setTucked(false)
      else if (y > last + 6) setTucked(true)
      else if (y < last - 6) setTucked(false)
      last = y
    }
    onScroll()
    window.addEventListener('scroll', onScroll, { passive: true })
    return () => window.removeEventListener('scroll', onScroll)
  }, [hides])

  useEffect(() => {
    const setBar = (height: string) => document.documentElement.style.setProperty('--bar', height)
    const el = header.current
    if (hidden || bare || !el) return setBar('calc(0rem + env(safe-area-inset-top, 0px))')
    const measure = () => setBar(`${Math.floor(el.getBoundingClientRect().height)}px`)
    measure()
    const watcher = new ResizeObserver(measure)
    watcher.observe(el, { box: 'border-box' })
    return () => watcher.disconnect()
  }, [hidden, bare])

  return (
    <>
      <header
        ref={header}
        data-stuck="always"
        onFocus={() => setTucked(false)}
        className={cx(
          'z-40 pr-[env(safe-area-inset-right)] pl-[env(safe-area-inset-left)] transition-[background-color,transform] duration-200',
          !bare && 'sticky top-0',
          (!bare || gone || savedCopy) && 'pt-[env(safe-area-inset-top)]',
          hidden && '-translate-y-full',
          !scrolled
            ? 'bg-transparent'
            : wide
              ? 'bg-base-950/75 shadow-[0_1px_0_rgb(255_255_255/0.05)] backdrop-blur-xl backdrop-saturate-150'
              : 'bg-base-950 shadow-[0_1px_0_rgb(255_255_255/0.06)]',
        )}
      >
        {bare ? null : wide ? <DesktopBar /> : back ? <BackBar {...back} /> : <LogoBar />}
        {(!wide || bare) && (
          <div hidden>
            <NotificationPanel />
          </div>
        )}
        <UnreachableNotice />
        {!bare && <SavedCopyNotice />}
        {hidden && <div aria-hidden className="absolute inset-x-0 top-full h-[env(safe-area-inset-top)] bg-base-950" />}
      </header>
      {bare && <SavedCopyNotice />}
    </>
  )
}

function Logo() {
  return (
    <Link to="/" onClick={(e) => topIfHere(e, '/')} className="group flex shrink-0 items-baseline gap-1">
      <span className="font-display text-2xl font-bold tracking-tight text-white">Yoru</span>
      <span className="size-1.5 rounded-full bg-accent-500 transition-colors group-hover:bg-accent-400" />
    </Link>
  )
}

function LogoBar() {
  return (
    <div className="flex h-16 items-center justify-between px-4">
      <Logo />
      <div className="flex items-center gap-2">
        <UpdateButton compact />
        <CatalogueStatus label={false} />
      </div>
    </div>
  )
}

function BackBar({ parent, title, shown, tall }: Back) {
  const navigate = useNavigate()
  useLocation()
  const idx = historyIndex()
  const home = !parent.to && idx === 0
  const label = home ? 'Home' : parent.label
  const up = () => {
    if (!parent.to) {
      if (idx > 0) navigate(-1)
      else navigate('/')
      return
    }
    if (idx > 0 && isParent(trail.get(idx - 1), parent.to)) navigate(-1)
    else navigate(parent.to, { replace: true })
  }
  return (
    <div className={cx('flex items-center px-1', tall ? 'h-16' : 'h-13')}>
      <div className="flex flex-1 basis-0">
        <button
          type="button"
          onClick={up}
          aria-label={parent.to || home ? `Back to ${label}` : 'Back'}
          className="press flex min-h-11 min-w-11 items-center gap-0.5 rounded-lg pr-2 text-base font-medium whitespace-nowrap text-accent-300 transition-colors active:text-accent-200"
        >
          <svg viewBox="0 0 24 24" className="size-7 shrink-0" aria-hidden>
            <path d="M14.5 5.5 8 12l6.5 6.5" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
          {label}
        </button>
      </div>
      <p
        aria-hidden
        className={cx(
          'truncate px-1 text-center text-base font-semibold text-base-100 transition-opacity duration-200',
          !shown && 'opacity-0',
        )}
      >
        {title}
      </p>
      <div className="flex flex-1 basis-0 justify-end pr-3">
        <CatalogueStatus label={false} />
      </div>
    </div>
  )
}

function DesktopBar() {
  const updating = useUpdateOffered()
  return (
    <div className="mx-auto flex h-16 w-full max-w-[1600px] items-center gap-2 px-4 lg:gap-4 lg:px-6 min-[1800px]:max-w-[2400px] min-[1800px]:px-12">
      <BackButton />
      <Logo />
      <span className="h-6 w-px shrink-0 bg-base-800" />
      <nav aria-label="Main" className="flex items-center gap-1 self-stretch">
        <Tabs />
      </nav>
      <span aria-hidden className="flex-1 lg:hidden" />
      <SearchBox />
      <UpdateButton />
      <CatalogueStatus quiet={updating} />
      <TitleLanguage className={updating ? 'max-md:hidden' : undefined} />
      <DownloadsPanel />
      <NotificationPanel />
      <ProfileMenu />
    </div>
  )
}

const FURTHEST_KEY = 'yoru.history.furthest'
const readFurthest = () => {
  try {
    return Number(sessionStorage.getItem(FURTHEST_KEY)) || 0
  } catch {
    return 0
  }
}

function BackButton() {
  const navigate = useNavigate()
  useLocation()
  const idx = historyIndex()
  const furthest = useNavigationType() === NavigationType.Push ? idx : Math.max(readFurthest(), idx)
  useEffect(() => {
    try {
      sessionStorage.setItem(FURTHEST_KEY, String(furthest))
    } catch {}
  }, [furthest])
  const known = 'navigation' in window ? window.navigation : null
  const canBack = known ? known.canGoBack : idx > 0
  const canForward = known ? known.canGoForward : idx < furthest
  const arrow = (d: string) => (
    <svg viewBox="0 0 24 24" className="size-5" fill="none" stroke="currentColor" strokeWidth={1.8} strokeLinecap="round" strokeLinejoin="round">
      <path d={d} />
    </svg>
  )
  const cls =
    'tap relative grid size-9 shrink-0 place-items-center rounded-full text-base-300 transition-colors hover:bg-base-800 hover:text-white disabled:opacity-25 disabled:hover:bg-transparent'
  return (
    <div className="flex shrink-0 items-center max-md:hidden">
      <button type="button" onClick={() => navigate(-1)} disabled={!canBack} aria-label="Back" title="Back" className={cls}>
        {arrow('M15 5l-7 7 7 7')}
      </button>
      <button
        type="button"
        onClick={() => navigate(1)}
        disabled={!canForward}
        aria-label="Forward"
        title="Forward"
        className={cls}
      >
        {arrow('M9 5l7 7-7 7')}
      </button>
    </div>
  )
}

const NAV: { place: Place; to: string; label: string }[] = [
  { place: 'home', to: '/', label: 'Home' },
  { place: 'search', to: '/browse', label: 'Search' },
  { place: 'schedule', to: '/schedule', label: 'Schedule' },
  { place: 'library', to: '/library', label: 'Library' },
]

function Tabs() {
  const here = placeOf(useLocation().pathname)
  return (
    <>
      {NAV.map((tab) => {
        const active = here === tab.place
        return (
          <Link
            key={tab.to}
            to={tab.to}
            onClick={(e) => topIfHere(e, tab.to)}
            aria-current={active ? 'page' : undefined}
            className={cx(
              'relative flex shrink-0 items-center self-stretch px-2.5 text-sm font-medium transition-colors lg:px-3',
              'after:absolute after:inset-x-2.5 after:bottom-0 after:h-0.5 after:rounded-full after:transition-colors lg:after:inset-x-3',
              active ? 'text-white after:bg-accent-400' : 'text-base-400 hover:text-white after:bg-transparent',
            )}
          >
            {tab.label}
          </Link>
        )
      })}
    </>
  )
}

function TitleLanguage({ className }: { className?: string }) {
  const { japanese, settling, choose } = useTitleLanguage()
  return (
    <button
      type="button"
      onClick={() => choose(!japanese)}
      disabled={settling}
      aria-label={japanese ? 'Show names in: Romaji (JP). Switch to English (EN)' : 'Show names in: English (EN). Switch to Romaji (JP)'}
      title={japanese ? 'Show names in: Romaji. Click for English' : 'Show names in: English. Click for Romaji'}
      className={cx(
        'tap group/titles relative flex shrink-0 items-center gap-0.5 rounded-lg p-0.5 text-xs font-semibold ring-1 ring-white/10 transition-colors hover:ring-white/20',
        className,
      )}
    >
      {['EN', 'JP'].map((label) => (
        <span
          key={label}
          className={cx(
            'rounded-md px-2 py-1 transition-colors',
            (label === 'JP') === japanese ? 'bg-base-800 text-white' : 'text-base-500 group-hover/titles:text-base-300',
          )}
        >
          {label}
        </span>
      ))}
    </button>
  )
}

const MENU_ITEMS = [
  { to: '/stats', label: 'Statistics', icon: <StatsIcon /> },
  { to: '/local', label: 'Local files', icon: <FolderIcon /> },
  { to: '/settings', label: 'Settings', icon: <GearIcon /> },
]

function ProfileMenu() {
  const [open, setOpen] = useState(false)
  const [exitAsk, setExitAsk] = useState<ExitStops | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const menu = useRef<HTMLDivElement>(null)
  const byKey = useRef(false)
  const close = useCallback(() => setOpen(false), [])
  const dismiss = useCallback(() => {
    if (menu.current?.contains(document.activeElement)) trigger.current?.focus()
    setOpen(false)
  }, [])
  const ref = useDismiss<HTMLDivElement>(dismiss, open)

  const { user, title, line, attention } = useAccount()
  const fresh = useNewSettings().unseen
  const access = useAccess()
  const youHere = placeOf(useLocation().pathname) === 'you'

  useEffect(() => {
    if (open && byKey.current) menuItems(menu.current)[0]?.focus()
  }, [open])

  return (
    <div
      className="relative shrink-0"
      ref={ref}
      onBlur={(e) => {
        if (open && e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) close()
      }}
    >
      <button
        ref={trigger}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={['Profile and settings', attention && 'reconnect to resume syncing', fresh && 'new settings since your update']
          .filter(Boolean)
          .join(', ')}
        onClick={(e) => {
          byKey.current = e.detail === 0
          setOpen((v) => !v)
        }}
        onKeyDown={(e) => {
          if (open && e.key === 'ArrowDown') {
            e.preventDefault()
            menuItems(menu.current)[0]?.focus()
          }
        }}
        className={cx(
          'tap relative grid size-9 place-items-center rounded-full bg-base-800 text-base-200 transition-[background-color,box-shadow] duration-150 hover:bg-base-700',
          user && 'p-0.5',
          (open || youHere) && 'ring-2 ring-base-100 ring-offset-2 ring-offset-base-950',
        )}
      >
        <Avatar name={user} className="size-full" />
        {(attention || fresh) && (
          <span
            className={cx(
              'absolute -top-0.5 -right-0.5 size-2.5 rounded-full ring-2 ring-base-950',
              attention ? 'bg-amber-400' : 'bg-accent-400',
            )}
          />
        )}
      </button>

      {open && (
        <div
          ref={menu}
          role="menu"
          aria-label="Profile"
          onKeyDown={walkMenu}
          className="absolute right-0 z-50 mt-2.5 scrollbar-thin max-h-[calc(100dvh-4.5rem)] w-80 max-w-[calc(100vw-1rem)] origin-top-right animate-rise overflow-y-auto rounded-sheet bg-base-750 p-2 shadow-lift backdrop-blur-xl"
        >
          <Link
            role="menuitem"
            to="/settings?tab=Accounts"
            onClick={close}
            className="group flex items-center gap-3 rounded-xl p-2 transition-colors hover:bg-base-800 focus:outline-hidden focus-visible:bg-base-800 focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset"
          >
            <Avatar name={user} className="size-10 ring-1 ring-white/10" letter="text-lg" />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm font-semibold text-white">{title}</span>
              {attention ? (
                <span className="block truncate text-xs text-amber-300">Reconnect to resume syncing</span>
              ) : (
                <span className="block truncate text-xs text-base-400">{line}</span>
              )}
            </span>
            <Chevron className="transition-colors group-hover:text-base-300" />
          </Link>

          <div className="my-2 h-px bg-base-700" />
          <ListShortcuts close={close} />
          <div className="my-2 h-px bg-base-700" />

          {access.data?.host ? (
            <DownloadsItem key="pc" close={close} useLine={usePcLine} />
          ) : access.data ? (
            <DownloadsItem key="device" close={close} useLine={useDeviceLine} />
          ) : (
            <DownloadsItem key="none" close={close} useLine={useNoLine} />
          )}
          {MENU_ITEMS.map((item) => {
            const news = fresh && item.to === '/settings'
            return (
              <NavLink
                key={item.to}
                role="menuitem"
                to={news ? '/settings?tab=New' : item.to}
                onClick={close}
                className={({ isActive }) => cx(menuRow, isActive ? 'bg-base-800 text-white' : 'text-base-200')}
              >
                <span className={iconChip}>{item.icon}</span>
                {item.label}
                {news && <span className="ml-auto rounded bg-accent-500/20 px-1.5 py-0.5 text-xs font-medium text-accent-200">New</span>}
              </NavLink>
            )
          })}
          <button
            type="button"
            role="menuitem"
            onClick={() => {
              dismiss()
              window.dispatchEvent(new Event(SHOW_SHORTCUTS))
            }}
            className={cx(menuRow, 'w-full text-left text-base-200')}
          >
            <span className={iconChip}>
              <KeyboardIcon />
            </span>
            Keyboard shortcuts
            <kbd className="ml-auto rounded border border-base-700 bg-base-800 px-1.5 font-mono text-xs leading-5 text-base-400">
              ?
            </kbd>
          </button>
          <InstallItem close={close} />
          {access.data?.host && (
            <ExitItem
              onAsk={(stops) => {
                trigger.current?.focus()
                close()
                setExitAsk(stops)
              }}
            />
          )}
        </div>
      )}
      {exitAsk && <ExitDialog stops={exitAsk} onClose={() => setExitAsk(null)} />}
    </div>
  )
}

function DownloadsItem({ close, useLine }: { close: () => void; useLine: () => DownloadsLine }) {
  const { activity, words, idle } = useLine()
  return (
    <NavLink
      role="menuitem"
      to="/downloads"
      onClick={close}
      className={({ isActive }) => cx(menuRow, isActive ? 'bg-base-800 text-white' : 'text-base-200')}
    >
      <span className={iconChip}>
        <DownloadIcon />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block">Downloads</span>
        {!idle && words && <span className="block truncate text-xs text-base-400">{words}</span>}
      </span>
      <MiniRing activity={activity} />
    </NavLink>
  )
}

function InstallItem({ close }: { close: () => void }) {
  const state = useInstall()
  const navigate = useNavigate()
  if (state === 'installed') return null
  return (
    <button
      type="button"
      role="menuitem"
      onClick={() => {
        close()
        if (state === 'ready') void install()
        else navigate('/settings?tab=Devices')
      }}
      className={cx(menuRow, 'w-full text-left text-base-200')}
    >
      <span className={iconChip}>
        <InstallIcon />
      </span>
      Install Yoru
    </button>
  )
}

function ExitItem({ onAsk }: { onAsk: (stops: ExitStops) => void }) {
  const { summary, choose, exiting, done, checking, failed } = useExitCheck(onAsk)
  const sub = done ? 'Open it again to carry on.' : exiting ? '' : summary
  return (
    <>
      <div className="my-2 h-px bg-base-700" />
      <button
        type="button"
        role="menuitem"
        onClick={() => void choose()}
        disabled={exiting || checking}
        className={cx(menuRow, 'w-full text-left text-base-200')}
      >
        <span className={iconChip}>
          <PowerIcon />
        </span>
        <span className="min-w-0 flex-1">
          <span className="block">{done ? 'Yoru is closed' : exiting ? 'Yoru is exiting…' : 'Exit Yoru'}</span>
          {sub && <span className="block truncate text-xs text-base-400">{sub}</span>}
        </span>
      </button>
      {failed && <p className="px-2 pt-1 text-xs text-red-300">{failed}</p>}
    </>
  )
}

const menuRow =
  'group flex items-center gap-3 rounded-lg px-2 py-1.5 text-sm transition-colors hover:bg-base-800 hover:text-white focus:outline-hidden focus-visible:bg-base-800 focus-visible:text-white focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset pointer-coarse:py-2'
const iconChip =
  'grid size-7 shrink-0 place-items-center rounded-md bg-base-800 text-base-400 ring-1 ring-white/5 transition-colors group-hover:bg-base-750 group-hover:text-base-100 group-focus-visible:text-base-100'

function ListShortcuts({ close }: { close: () => void }) {
  const counts = useLibraryCounts().data
  return (
    <>
      <div className="flex items-center justify-between px-2 pb-1.5">
        <span className="text-xs font-medium text-base-400">My list</span>
        <Link
          role="menuitem"
          to="/library"
          onClick={close}
          className="tap relative rounded text-xs font-medium text-accent-300 transition-colors hover:text-accent-300 focus:outline-hidden focus-visible:ring-2 focus-visible:ring-accent-400"
        >
          {counts?.total ? `All ${counts.total}` : 'All'}
        </Link>
      </div>
      <div className="grid grid-cols-2 gap-1">
        {LIST_STATUSES.map((status) => {
          const n = counts?.statuses[status.value] ?? 0
          return (
            <Link
              key={status.value}
              role="menuitem"
              to={`/library?status=${status.value}`}
              onClick={close}
              className="flex min-h-10 items-center justify-between gap-2 rounded-lg bg-base-800 px-3 text-sm text-base-200 transition-colors hover:bg-base-750 hover:text-white focus:outline-hidden focus-visible:bg-base-750 focus-visible:text-white focus-visible:ring-2 focus-visible:ring-accent-400 focus-visible:ring-inset pointer-coarse:min-h-11"
            >
              <span className="truncate">{status.label}</span>
              {counts && (
                <span className={cx('text-xs tabular-nums', n > 0 ? 'text-base-300' : 'text-base-500')}>{n}</span>
              )}
            </Link>
          )
        })}
      </div>
    </>
  )
}

function InstallIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <rect x="6" y="2.5" width="12" height="19" rx="2.5" fill="none" stroke="currentColor" strokeWidth="1.7" />
      <path d="M12 7v7m0 0 3-3m-3 3-3-3" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function PowerIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path d="M12 4v7" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
      <path d="M7.4 7.1a7 7 0 1 0 9.2 0" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}

function KeyboardIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <rect x="3" y="6" width="18" height="12" rx="2" fill="none" stroke="currentColor" strokeWidth="1.6" />
      <path d="M7 10h.01M10.5 10h.01M14 10h.01M17 10h.01M8 14h8" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" />
    </svg>
  )
}

function DownloadIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path d="M12 4v10m0 0 4-4m-4 4-4-4" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
      <path d="M5 18h14" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}

function StatsIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path d="M5 19v-6m7 6V5m7 14v-9" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}

function FolderIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <path d="M4 7.5A1.5 1.5 0 0 1 5.5 6h3.4a1.5 1.5 0 0 1 1.2.6l.9 1.2h7.5A1.5 1.5 0 0 1 20 9.3v8.2a1.5 1.5 0 0 1-1.5 1.5h-13A1.5 1.5 0 0 1 4 17.5v-10Z" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinejoin="round" />
    </svg>
  )
}

function GearIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
      <circle cx="12" cy="12" r="3" fill="none" stroke="currentColor" strokeWidth="1.6" />
      <path d="M12 3.5v2m0 13v2M20.5 12h-2m-13 0h-2m14.1-6.1-1.4 1.4M7.8 16.2l-1.4 1.4m12.3 0-1.4-1.4M7.8 7.8 6.4 6.4" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}
