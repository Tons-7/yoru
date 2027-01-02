import { useState, type ReactNode } from 'react'
import { Link } from 'react-router-dom'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { api, type AlertShow } from '../lib/api'
import { cx, dayAndTime, starts, whenPast } from '../lib/format'
import { notificationBody, useAccess, useAlertsOff, useNotifications, useNow, useSetPref } from '../lib/queries'
import {
  episodeToPlay,
  feedTitle,
  onlyThese,
  rowsOf,
  upToShown,
  useAlertShows,
  useAlertSwitch,
  useDeviceAlerts,
  useRemoveAlerts,
  type DeviceAlerts,
  type FeedItem,
  type FeedRow,
} from '../lib/alerts'
import { notificationTarget } from '../lib/notifications'
import { appleTouchDevice, runningInstalled, secureLink } from '../lib/install'
import { testPush } from '../lib/push'
import { useDeviceWord } from '../lib/shelf'
import { buttonClass } from '../lib/ui'
import { AlertPill, BellGlyph } from './AlertPill'
import { MoreMenu, type MoreItem } from './MoreMenu'
import { Button, ConfirmInline, Empty, ErrorState, LinkButton, PageHeader, RefreshFailed, Skeleton } from './ui'

export function NotificationsView() {
  const [limit, setLimit] = useState(100)
  const feed = useNotifications(limit)
  const alerts = useAlertShows()
  const alertsOff = useAlertsOff()
  const qc = useQueryClient()
  const now = useNow() / 1000
  const [confirmClear, setConfirmClear] = useState(false)
  const refresh = () => qc.invalidateQueries({ queryKey: ['notifications'] })
  const read = useMutation({
    mutationFn: (ids?: number[]) => api.post(`/api/notifications/read${ids ? onlyThese(ids) : upToShown(feed.data?.last)}`),
    onSettled: refresh,
  })
  const clear = useMutation({
    mutationFn: () => api.del(`/api/notifications${upToShown(feed.data?.last)}`),
    onSuccess: () => setConfirmClear(false),
    onSettled: refresh,
  })
  const remove = useRemoveAlerts()

  const items = (feed.data?.items ?? []) as FeedItem[]
  const loaded = feed.data?.all.length ?? 0
  const unread = feed.data?.unread ?? 0
  const midnight = new Date(now * 1000).setHours(0, 0, 0, 0) / 1000
  const today = rowsOf(items.filter((n) => n.createdAt >= midnight))
  const earlier = rowsOf(items.filter((n) => n.createdAt < midnight))
  const shows = alerts.data?.shows ?? []
  const [silenced, setSilenced] = useState<{ at: number; ids: number[] }>({ at: 0, ids: [] })
  const off = silenced.at === alerts.dataUpdatedAt ? silenced.ids : []
  const next = shows.find((s) => s.nextAiringAt && s.nextAiringAt > now && !off.includes(s.animeId))
  const onAlert = (id: number, on: boolean) =>
    setSilenced((was) => {
      const ids = was.at === alerts.dataUpdatedAt ? was.ids.filter((x) => x !== id) : []
      return { at: alerts.dataUpdatedAt, ids: on ? ids : [...ids, id] }
    })

  const rowProps = {
    now,
    onRead: (ids: number[]) => ids.length > 0 && read.mutate(ids),
    onRemove: remove,
  }

  return (
    <div className="space-y-5">
      <PageHeader
        title="Notifications"
        meta={unread > 0 && <span className="text-sky-300">{unread} new</span>}
        actions={
          items.length > 0 && (
            <>
              {unread > 0 && (
                <Button onClick={() => read.mutate(undefined)} disabled={read.isPending}>
                  Mark all read
                </Button>
              )}
              {confirmClear ? (
                <ConfirmInline
                  label="Clear all"
                  onConfirm={() => clear.mutate()}
                  onCancel={() => setConfirmClear(false)}
                  pending={clear.isPending}
                />
              ) : (
                <Button variant="ghost" onClick={() => setConfirmClear(true)}>
                  Clear
                </Button>
              )}
            </>
          )
        }
      />

      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_22rem] lg:gap-8 xl:grid-cols-[minmax(0,1fr)_28rem]">
        <div className="space-y-4 max-lg:order-2 lg:col-start-2 lg:row-start-1">
          <DeviceStatus />
          {next && !alertsOff && <NextAlert show={next} now={now} />}
          <AlertShows result={alerts} now={now} off={alertsOff} silenced={off} onAlert={onAlert} />
        </div>

        <div className="space-y-5 max-lg:order-1 lg:col-start-1 lg:row-start-1">
          {feed.isError && feed.data && <RefreshFailed retry={() => void feed.refetch()} />}
          {feed.isError && !feed.data ? (
            <ErrorState error={feed.error} retry={() => feed.refetch()} />
          ) : feed.isPending ? (
            <Skeleton className="h-64 w-full" />
          ) : items.length === 0 ? (
            <Empty
              card
              icon={<BellGlyph filled={false} className="size-6" />}
              title="Nothing new yet"
              hint={
                alertsOff
                  ? "Alerts are off for every show. New episodes land here once they're back on."
                  : next
                    ? 'New episodes of shows that alert you land here.'
                    : 'Tap Alert on a show to hear when new episodes are out.'
              }
              action={
                <LinkButton to="/schedule?view=coming" variant="primary">
                  Open schedule
                </LinkButton>
              }
            />
          ) : (
            <>
              <FeedSection title="Today" rows={today} {...rowProps} />
              <FeedSection title="Earlier" rows={earlier} {...rowProps} />
              {(feed.isPlaceholderData || (loaded >= limit && limit < 500)) && (
                <Button onClick={() => setLimit((l) => Math.min(500, l + 100))} disabled={feed.isPlaceholderData}>
                  {feed.isPlaceholderData ? 'Loading…' : 'Show older'}
                </Button>
              )}
              {!feed.isPlaceholderData && loaded >= 500 && (
                <p className="px-1 text-[13px] text-base-400">
                  These are the newest 500. Mark all read and Clear reach the older ones too.
                </p>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  )
}

function FeedSection({
  title,
  rows,
  now,
  onRead,
  onRemove,
}: {
  title: string
  rows: FeedRow[]
  now: number
  onRead: (ids: number[]) => void
  onRemove: (row: FeedRow) => void
}) {
  if (rows.length === 0) return null
  return (
    <section>
      <h2 className="mb-2 px-1 text-[13px] font-semibold text-base-400">{title}</h2>
      <ul className="surface divide-y divide-line overflow-hidden">
        {rows.map((row) => (
          <FeedRowItem key={row.key} row={row} now={now} onRead={onRead} onRemove={onRemove} />
        ))}
      </ul>
    </section>
  )
}

function FeedRowItem({
  row,
  now,
  onRead,
  onRemove,
}: {
  row: FeedRow
  now: number
  onRead: (ids: number[]) => void
  onRemove: (row: FeedRow) => void
}) {
  const n = row.lead
  const title = feedTitle(row)
  const when = whenPast(n.createdAt, now * 1000)
  const release = n.kind === 'release' && !!n.animeId
  const words = release && n.show ? title.slice(`${n.show} · `.length) : ''
  const first = episodeToPlay(row)
  const play = release ? `/watch/${n.animeId}/${first}` : null
  const menu: MoreItem[] = [
    ...(row.unread.length > 0 ? [{ label: 'Mark read', run: () => onRead(row.unread) }] : []),
    ...(n.animeId ? [{ label: 'Go to show', to: `/anime/${n.animeId}` }] : []),
    { label: 'Remove', run: () => onRemove(row), danger: true },
  ]
  return (
    <li data-grow="row" className={cx('flex items-center gap-2 py-2 pr-2 pl-3', row.unread.length > 0 && 'bg-sky-400/5')}>
      <span
        aria-hidden
        className={cx('size-2 shrink-0 rounded-full', row.unread.length > 0 ? 'bg-sky-400' : 'bg-transparent')}
      />
      <Link
        to={play ?? notificationTarget(n)}
        onClick={() => onRead(row.unread)}
        className="flex min-w-0 flex-1 items-center gap-3 rounded-lg py-1"
      >
        {n.cover ? (
          <img src={n.cover} alt="" loading="lazy" className="h-14 w-10 shrink-0 rounded object-cover" />
        ) : (
          <span className="grid h-14 w-10 shrink-0 place-items-center rounded bg-base-850 text-base-500">
            <BellGlyph filled={false} />
          </span>
        )}
        <span className="min-w-0">
          <span className={cx('line-clamp-2 text-sm', row.unread.length > 0 ? 'font-semibold text-base-100' : 'text-base-200')}>
            {words ? n.show : title}
          </span>
          {!release && n.body && <span className="line-clamp-2 text-xs text-base-400">{notificationBody(n)}</span>}
          <span className="block text-xs text-base-500">
            {words && <span className="text-base-300">{words} · </span>}
            {when}
            {row.unread.length > 0 && <span className="sr-only">, unread</span>}
          </span>
        </span>
      </Link>
      {play && (
        <Link
          to={play}
          onClick={() => onRead(row.unread)}
          aria-label={`Play episode ${first} of ${n.show ?? 'this show'}`}
          className="press grid size-11 shrink-0 place-items-center rounded-full bg-accent-500 text-on-accent transition-colors hover:bg-accent-600"
        >
          <svg viewBox="0 0 24 24" className="size-4" aria-hidden>
            <path d="M8 5.5v13l11-6.5-11-6.5Z" fill="currentColor" />
          </svg>
        </Link>
      )}
      <MoreMenu
        label={`More for ${title}`}
        title={words || title}
        detail={words ? n.show : undefined}
        items={menu}
        className="size-11 rounded-full"
      />
    </li>
  )
}

const STEPS: Record<'home-screen' | 'blocked' | 'blocked-app' | 'blocked-installed', string[]> = {
  'home-screen': [
    'In Safari, tap Share.',
    'Tap Add to Home Screen, then Add.',
    'Open Yoru from your Home Screen, come back here and tap Turn on.',
  ],
  blocked: [
    "Open this site's settings: the icon at the left of the address bar.",
    'Set Notifications to Allow.',
    'Reload Yoru, then tap Turn on here.',
  ],
  'blocked-app': [
    'Open the Settings app, then Notifications.',
    'Find Yoru and turn Allow Notifications on.',
    'Come back here and tap Turn on.',
  ],
  'blocked-installed': [
    'Hold the Yoru icon on your home screen and tap App info.',
    'Tap Notifications and allow them.',
    'Come back here and tap Turn on.',
  ],
}

function blockedSteps(): string[] {
  if (!runningInstalled()) return STEPS.blocked
  if (appleTouchDevice()) return STEPS['blocked-app']
  return window.matchMedia('(pointer: coarse)').matches ? STEPS['blocked-installed'] : STEPS.blocked
}

const STATUS: Record<DeviceAlerts, { word: string; hint: string }> = {
  on: { word: 'On', hint: 'New episodes reach this {device}, even with Yoru closed.' },
  'open-only': {
    word: 'Only while Yoru is open',
    hint: 'With Yoru closed, alerts need its secure (https) address, or a browser that supports them.',
  },
  off: { word: 'Off', hint: "This {device} doesn't get alerts yet." },
  blocked: { word: 'Blocked by your browser', hint: 'The browser said no to notifications for Yoru.' },
  'home-screen': {
    word: 'Needs Yoru on your Home Screen',
    hint: 'On an iPhone, alerts only reach Yoru added to the Home Screen.',
  },
}

function DeviceStatus() {
  const device = useDeviceWord()
  const alertsOff = useAlertsOff()
  const setPref = useSetPref()
  const access = useAccess()
  const { state, push, busy, error, set } = useDeviceAlerts()
  const [help, setHelp] = useState(false)
  const test = useMutation({ meta: { inline: true }, mutationFn: testPush })

  if (alertsOff) {
    return (
      <StatusCard
        label="Alerts"
        word="Off for every show"
        hint="Nothing alerts you until they're back on."
        action={
          <Button
            variant="primary"
            onClick={() => setPref.mutate({ key: 'notify.enabled', value: 'true' })}
            disabled={setPref.isPending}
          >
            Turn on
          </Button>
        }
      />
    )
  }
  if (!state) return <Skeleton className="h-24 w-full" />

  const steps = state === 'home-screen' ? STEPS['home-screen'] : state === 'blocked' ? blockedSteps() : null
  const { word, hint } = STATUS[state]
  const insecure = state === 'open-only' && push === 'insecure'
  const unfinished = state === 'open-only' && push === 'off'
  const allowed = typeof Notification !== 'undefined' && Notification.permission === 'granted'

  if (push === 'insecure' && !allowed) {
    const secure = secureLink(access.data?.urls)
    const host = access.data?.host === true
    return (
      <StatusCard
        label={`Alerts on this ${device}`}
        word="Needs Yoru's secure address"
        hint={
          secure
            ? 'This browser only allows alerts on the https address.'
            : host
              ? 'This browser only allows alerts on an https address. Turn it on in Settings › Phones and TVs.'
              : "This browser only allows alerts on an https address. It's set up on the PC Yoru runs on, in Settings › Phones and TVs."
        }
        action={
          secure ? (
            <a href={secure} className={buttonClass('primary')}>
              Open the secure address
            </a>
          ) : host ? (
            <LinkButton to="/settings?tab=Devices" variant="primary">
              Open Settings
            </LinkButton>
          ) : null
        }
      />
    )
  }

  return (
    <StatusCard
      label={`Alerts on this ${device}`}
      word={word}
      hint={
        insecure
          ? "With Yoru closed, alerts need its secure (https) address. It's set up on the PC Yoru runs on, in Settings › Phones and TVs."
          : unfinished
            ? "Alerts with Yoru closed aren't set up yet. Tap Turn on to try again."
            : hint.replace('{device}', device)
      }
      action={
        steps ? (
          <Button variant="primary" onClick={() => setHelp((v) => !v)} aria-expanded={help}>
            {state === 'home-screen' ? 'Show me how' : 'How to fix'}
          </Button>
        ) : state === 'off' ? (
          <Button variant="primary" onClick={() => void set(true)} disabled={busy}>
            Turn on
          </Button>
        ) : (
          <>
            {state === 'on' && (
              <Button onClick={() => test.mutate(undefined, { onSuccess: () => window.setTimeout(() => test.reset(), 3000) })} disabled={test.isPending}>
                {test.isPending ? 'Sending…' : test.isSuccess ? 'Sent' : 'Send a test'}
              </Button>
            )}
            {unfinished && (
              <Button variant="primary" onClick={() => void set(true)} disabled={busy}>
                Turn on
              </Button>
            )}
            <Button variant="ghost" onClick={() => void set(false)} disabled={busy}>
              Turn off
            </Button>
          </>
        )
      }
    >
      {steps && help && (
        <ol data-grow="row" className="mt-3 list-decimal space-y-1 pl-5 text-sm text-base-300">
          {steps.map((step) => (
            <li key={step}>{step}</li>
          ))}
        </ol>
      )}
      {(error || test.isError) && <p className="mt-2 text-xs text-red-300">{error || (test.error as Error).message}</p>}
    </StatusCard>
  )
}

function StatusCard({
  label,
  word,
  hint,
  action,
  children,
}: {
  label: string
  word: string
  hint: string
  action: ReactNode
  children?: ReactNode
}) {
  return (
    <section className="surface p-4">
      <p className="text-xs font-medium text-base-400">{label}</p>
      <p className="mt-0.5 font-semibold text-base-100">{word}</p>
      <p className="mt-0.5 text-sm text-base-400">{hint}</p>
      {action && <div className="mt-3 flex flex-wrap items-center gap-2">{action}</div>}
      {children}
    </section>
  )
}

function NextAlert({ show, now }: { show: AlertShow; now: number }) {
  return (
    <section className="surface p-4">
      <p className="text-xs font-medium text-base-400">Next alert</p>
      <Link to={`/anime/${show.animeId}`} className="mt-0.5 line-clamp-2 font-semibold text-base-100 hover:text-white">
        {show.title}
        {show.nextEpisode ? ` · Ep ${show.nextEpisode}` : ''}
      </Link>
      <p className="mt-0.5 text-sm text-base-400 tabular-nums">
        Airs {dayAndTime(show.nextAiringAt!, now * 1000)}. The alert comes once it's out.
      </p>
    </section>
  )
}

function AlertShows({
  result,
  now,
  off,
  silenced,
  onAlert,
}: {
  result: ReturnType<typeof useAlertShows>
  now: number
  off: boolean
  silenced: number[]
  onAlert: (id: number, on: boolean) => void
}) {
  const shows = result.data?.shows ?? []
  const count = shows.filter((s) => !silenced.includes(s.animeId) && s.status !== 'FINISHED' && s.status !== 'CANCELLED').length
  return (
    <section>
      <h2 className="mb-2 px-1 text-[13px] font-semibold text-base-400">
        {off ? 'Shows that alert you once alerts are back on' : 'Shows that alert you'}
        {count > 0 && <span className="font-normal text-base-500"> · {count}</span>}
      </h2>
      {result.isError && !result.data ? (
        <ErrorState error={result.error} retry={() => result.refetch()} />
      ) : result.isPending ? (
        <Skeleton className="h-32 w-full" />
      ) : shows.length === 0 ? (
        <p className="surface p-4 text-sm text-base-400">None yet. Tap Alert on a show to hear when new episodes are out.</p>
      ) : (
        <ul className="surface divide-y divide-line overflow-hidden">
          {shows.map((show) => (
            <AlertShowRow
              key={show.animeId}
              show={show}
              now={now}
              off={off}
              on={!silenced.includes(show.animeId)}
              onAlert={(on) => onAlert(show.animeId, on)}
            />
          ))}
        </ul>
      )}
      <p className="mt-2 text-xs text-base-500">Shows you mark Watching alert you too.</p>
    </section>
  )
}

function showMeta(show: AlertShow, now: number): string {
  if (show.nextAiringAt && show.nextAiringAt > now) return `Ep ${show.nextEpisode} · ${dayAndTime(show.nextAiringAt, now * 1000)}`
  if (show.status === 'FINISHED') return 'Finished airing'
  if (show.status === 'CANCELLED') return 'Cancelled'
  if (show.nextAiringAt && show.nextEpisode) return `Ep ${show.nextEpisode} aired ${dayAndTime(show.nextAiringAt, now * 1000)}`
  return (show.status === 'NOT_YET_RELEASED' && starts(show.startDate)) || 'No date yet'
}

function AlertShowRow({
  show,
  now,
  off,
  on,
  onAlert,
}: {
  show: AlertShow
  now: number
  off: boolean
  on: boolean
  onAlert: (on: boolean) => void
}) {
  const { change, pending } = useAlertSwitch(show.animeId, show.title, onAlert)
  return (
    <li data-grow="row" className="flex items-center gap-3 py-2 pr-3 pl-3">
      <Link to={`/anime/${show.animeId}`} className="flex min-w-0 flex-1 items-center gap-3">
        {show.cover ? (
          <img src={show.cover} alt="" loading="lazy" className="h-14 w-10 shrink-0 rounded object-cover" />
        ) : (
          <span className="h-14 w-10 shrink-0 rounded bg-base-850" />
        )}
        <span className="min-w-0">
          <span className="line-clamp-2 text-sm font-medium text-base-100">{show.title}</span>
          <span className="block text-xs text-base-500 tabular-nums">
            {showMeta(show, now)}
            {show.because === 'watching' && ' · Watching'}
          </span>
        </span>
      </Link>
      <AlertPill on={on} title={show.title} onToggle={() => change(!on)} pending={pending} disabled={off} />
    </li>
  )
}
