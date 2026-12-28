import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Link, useNavigate } from 'react-router-dom'
import { useMutation, useQueryClient } from '@tanstack/react-query'
import { api } from '../lib/api'
import { cx, whenPast } from '../lib/format'
import { FEED_TOP, notificationBody, useAccess, useNotifications, useNow } from '../lib/queries'
import { episodeToPlay, feedTitle, onlyThese, rowsOf, upToShown, useRemoveAlerts, type FeedItem, type FeedRow } from '../lib/alerts'
import { Badge, Button, ConfirmInline, Skeleton } from './ui'
import { focusBeside, useAnchorBox, useDismiss, useModalFocus } from '../lib/hooks'
import { desktopNotifyWanted, notificationTarget } from '../lib/notifications'

export function NotificationPanel() {
  const [open, setOpen] = useState(false)
  const [confirmClear, setConfirmClear] = useState(false)
  const panelRef = useRef<HTMLDivElement>(null)
  useModalFocus(panelRef, open)
  const close = useCallback(() => {
    setOpen(false)
    setConfirmClear(false)
  }, [])
  const ref = useDismiss<HTMLDivElement>(close, open)
  const trigger = useRef<HTMLButtonElement>(null)

  const qc = useQueryClient()
  const now = useNow()
  const { data, isError, refetch } = useNotifications()
  const unread = data?.unread ?? 0
  const items = data?.items ?? []
  const rows = rowsOf(items)
    .toSorted((a, b) => Number(b.unread.length > 0) - Number(a.unread.length > 0))
    .slice(0, 8)
  useDesktopNotifications(data?.all)
  useReadAlertsClosed(data?.all, data?.last)
  useEffect(() => {
    if (!data || !('setAppBadge' in navigator)) return
    void (unread > 0 ? navigator.setAppBadge(unread) : navigator.clearAppBadge()).catch(() => {})
  }, [data, unread])

  const refresh = () => qc.invalidateQueries({ queryKey: ['notifications'] })
  const markRead = useMutation({
    mutationFn: (ids?: number[]) => api.post(`/api/notifications/read${ids ? onlyThese(ids) : upToShown(data?.last)}`),
    onSettled: refresh,
  })
  const clear = useMutation({
    mutationFn: () => api.del(`/api/notifications${upToShown(data?.last)}`),
    onSettled: refresh,
  })
  const remove = useRemoveAlerts()

  const box = useAnchorBox(trigger, open)
  const seeAll = useRef<HTMLAnchorElement>(null)
  const toAll = () => seeAll.current?.focus()

  return (
    <div className="relative shrink-0" ref={ref}>
      <button
        ref={trigger}
        type="button"
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-label={unread ? `${unread} unread notifications` : 'Notifications'}
        onClick={() => {
          if (open) return close()
          setOpen(true)
          void refetch()
        }}
        className="tap relative grid size-9 place-items-center rounded-full text-base-300 transition-colors hover:bg-base-800 hover:text-white"
      >
        <BellIcon />
        {unread > 0 && (
          <span
            aria-hidden
            className="absolute -top-0.5 -right-0.5 h-4 min-w-4 rounded-full bg-sky-400 px-1 text-center text-[10px] leading-4 font-bold text-base-950 tabular-nums ring-2 ring-base-950"
          >
            {unread > 9 ? '9+' : unread}
          </span>
        )}
      </button>

      {open && box &&
        createPortal(
          <div
            ref={panelRef}
            role="dialog"
            aria-label="Notifications"
            data-portal-menu
            style={{
              top: box.bottom + 8,
              maxHeight: window.innerHeight - box.bottom - 16,
              width: Math.min(320, window.innerWidth - 16),
              right: Math.min(
                Math.max(8, window.innerWidth - box.right),
                window.innerWidth - 8 - Math.min(320, window.innerWidth - 16),
              ),
            }}
            className="fixed z-50 flex animate-rise flex-col overflow-hidden rounded-sheet bg-base-750 shadow-panel"
          >
            <div className="flex shrink-0 items-center justify-between gap-2 border-b border-line px-3 py-2">
              <p className="text-sm font-medium text-base-100">
                Notifications
                {unread > 0 && (
                  <span className="ml-1.5">
                    <Badge tone="sky">{unread}</Badge>
                  </span>
                )}
              </p>
              <div className="flex items-center gap-1 pointer-coarse:gap-2">
                {unread > 0 && !confirmClear && (
                  <button
                    onClick={(e) => {
                      focusBeside(e.currentTarget, 'button', e.currentTarget.parentElement, toAll)
                      markRead.mutate(undefined)
                    }}
                    className="rounded px-1.5 py-0.5 text-xs text-base-400 transition-colors hover:bg-base-800 hover:text-white pointer-coarse:min-h-11 pointer-coarse:px-3"
                  >
                    Mark all read
                  </button>
                )}
                {rows.length > 0 &&
                  (confirmClear ? (
                    <ConfirmInline
                      label="Clear all"
                      onConfirm={() => {
                        toAll()
                        clear.mutate()
                        setConfirmClear(false)
                      }}
                      onCancel={() => setConfirmClear(false)}
                      size="sm"
                    />
                  ) : (
                    <button
                      onClick={() => setConfirmClear(true)}
                      className="rounded px-1.5 py-0.5 text-xs text-base-400 transition-colors hover:bg-base-800 hover:text-red-300 pointer-coarse:min-h-11 pointer-coarse:px-3"
                    >
                      Clear
                    </button>
                  ))}
              </div>
            </div>

            {isError && rows.length === 0 ? (
              <div className="flex flex-col items-center gap-2 px-3 py-6 text-center text-xs text-red-300">
                Couldn't load notifications.
                <Button size="sm" onClick={() => void refetch()}>
                  Try again
                </Button>
              </div>
            ) : !data ? (
              <div role="status" aria-label="Loading" className="space-y-3 px-3 py-3">
                <Skeleton className="h-9 w-full" />
                <Skeleton className="h-9 w-full" />
              </div>
            ) : rows.length === 0 ? (
              <p className="px-3 py-6 text-center text-xs text-base-500">
                Nothing new yet. Tap Alert on a show to hear when new episodes are out.
              </p>
            ) : (
              <ul className="max-h-80 min-h-0 divide-y divide-base-800 overflow-y-auto scrollbar-thin">
                {rows.map((row) => (
                  <Row
                    key={row.key}
                    row={row}
                    now={now}
                    onOpen={() => {
                      if (row.unread.length > 0) markRead.mutate(row.unread)
                      close()
                    }}
                    onRemove={(pressed) => {
                      focusBeside(pressed, '[data-remove]', panelRef.current, toAll)
                      remove(row)
                    }}
                  />
                ))}
              </ul>
            )}

            <Link
              ref={seeAll}
              to="/notifications"
              onClick={close}
              className="block shrink-0 border-t border-line px-3 py-2 text-center text-xs text-base-400 transition-colors hover:bg-base-800 hover:text-white pointer-coarse:py-3"
            >
              See all
            </Link>
          </div>,
          document.body,
        )}
    </div>
  )
}

function Row({
  row,
  now,
  onOpen,
  onRemove,
}: {
  row: FeedRow
  now: number
  onOpen: () => void
  onRemove: (pressed: HTMLElement) => void
}) {
  const item = row.lead
  const unread = row.unread.length > 0
  const release = item.kind === 'release' && !!item.animeId
  return (
    <li data-grow="row" className="group/row relative">
      <Link
        to={release ? `/watch/${item.animeId}/${episodeToPlay(row)}` : notificationTarget(item)}
        onClick={onOpen}
        className={cx('block px-3 py-2 pr-8 transition-colors hover:bg-base-800', unread && 'bg-sky-400/5')}
      >
        <div className="flex items-start gap-2">
          {unread && (
            <span className="mt-1.5 size-1.5 shrink-0 rounded-full bg-sky-400">
              <span className="sr-only">Unread</span>
            </span>
          )}
          <div className="min-w-0">
            <p className="line-clamp-2 text-xs font-medium text-base-100">{feedTitle(row)}</p>
            {item.kind !== 'release' && item.body && (
              <p className="mt-0.5 line-clamp-2 text-xs text-base-400">{notificationBody(item)}</p>
            )}
            <p className="mt-0.5 text-xs text-base-500">{whenPast(item.createdAt, now)}</p>
          </div>
        </div>
      </Link>

      <button
        data-remove
        onClick={(e) => onRemove(e.currentTarget)}
        aria-label="Remove notification"
        className="tap absolute top-2 right-2 rounded p-1 text-base-400 transition-colors hover:text-red-300"
      >
        <svg viewBox="0 0 24 24" className="size-3" aria-hidden>
          <path d="m6 6 12 12M18 6 6 18" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" />
        </svg>
      </button>
    </li>
  )
}

const SEEN_KEY = 'yoru.notify.seen'
const MOST_POPS = 3

function useDesktopNotifications(items?: FeedItem[]) {
  const navigate = useNavigate()
  const access = useAccess()
  const host = access.isPending ? undefined : access.data?.host === true
  useEffect(() => {
    if (!items || host === undefined || typeof Notification === 'undefined') return
    const newest = items.reduce((m, n) => Math.max(m, n.id), 0)
    let seen = 0
    let first = true
    try {
      const stored = localStorage.getItem(SEEN_KEY)
      if (stored !== null && Number.isFinite(Number(stored))) {
        seen = Number(stored)
        first = false
      }
    } catch {
      first = true
    }
    const fresh = items.filter((n) => n.id > seen && !n.read).toReversed()
    if (!first && fresh.length > 0 && desktopNotifyWanted() && Notification.permission === 'granted') {
      void (navigator.serviceWorker?.getRegistration() ?? Promise.resolve(undefined))
        .catch(() => undefined)
        .then(async (reg) => {
          const pushed = await (reg?.pushManager?.getSubscription() ?? Promise.resolve(null)).catch(() => null)
          const wanted = pushed ? fresh.filter((n) => host && (n.kind === 'update' || n.kind === 'restore')) : fresh
          const pops =
            wanted.length > MOST_POPS
              ? [{ title: `${wanted.length} new alerts`, body: 'Open Yoru to see them.', tag: 'yoru-many', to: '/notifications' }]
              : wanted.map((n) => {
                  const named = n.kind === 'release' && n.show
                  return {
                    title: named || n.title,
                    body: named ? n.title : notificationBody(n),
                    tag: `yoru-${n.id}`,
                    to: notificationTarget(n),
                  }
                })
          for (const { title, body, tag, to } of pops) {
            const options = { body, tag, data: { url: new URL(to, window.location.href).href } }
            if (reg) {
              await reg.showNotification(title, options).catch(() => {})
              continue
            }
            try {
              const note = new Notification(title, options)
              note.onclick = () => {
                window.focus()
                void navigate(to)
              }
            } catch {
              return
            }
          }
        })
        .catch(() => {})
    }
    if (first || (newest !== seen && items.length > 0)) {
      try {
        localStorage.setItem(SEEN_KEY, String(newest))
      } catch {}
    }
  }, [items, host, navigate])
}

function useReadAlertsClosed(items?: FeedItem[], last = 0) {
  const newest = useRef(0)
  useEffect(() => {
    if (!items || !('serviceWorker' in navigator)) return
    const top = Math.max(newest.current, last)
    newest.current = top
    const oldest = items.length < FEED_TOP ? 0 : Math.min(...items.map((n) => n.id))
    const unread = new Set(items.filter((n) => !n.read).map((n) => n.id))
    const closeRead = async () => {
      const reg = await navigator.serviceWorker.getRegistration()
      for (const note of (await reg?.getNotifications()) ?? []) {
        const id = Number(/^yoru-(\d+)$/.exec(note.tag)?.[1])
        const done = (note.data as { done?: boolean } | null)?.done
        if (id >= oldest && id <= top && !unread.has(id) && !done) note.close()
      }
    }
    void closeRead().catch(() => {})
  }, [items, last])
}

function BellIcon() {
  return (
    <svg viewBox="0 0 24 24" className="size-5" aria-hidden>
      <path
        d="M6 9a6 6 0 1 1 12 0c0 3.5 1 5 1.5 5.5H4.5C5 14 6 12.5 6 9Z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
      <path d="M10 18a2 2 0 0 0 4 0" fill="none" stroke="currentColor" strokeWidth="1.6" />
    </svg>
  )
}
