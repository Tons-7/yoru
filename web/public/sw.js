const OFFLINE = 'yoru-offline-1'
const SAVED = 'yoru-saved'
const SHELL = 'yoru-shell-'

self.addEventListener('install', (event) => {
  self.skipWaiting()
  event.waitUntil(caches.open(OFFLINE).then((c) => c.add('/offline.html')).catch(() => {}))
})
self.addEventListener('activate', (event) =>
  event.waitUntil(
    caches
      .keys()
      .then((keys) => keys.filter((k) => k !== OFFLINE && k !== SAVED && !k.startsWith(SHELL)))
      .then((old) => Promise.all(old.map((k) => caches.delete(k))))
      .then(() => self.clients.claim()),
  ),
)

self.addEventListener('fetch', (event) => {
  const req = event.request
  const url = new URL(req.url)
  if (url.origin !== self.location.origin || req.method !== 'GET') return
  if (url.pathname.startsWith('/api/stream/saved-')) return event.respondWith(saved(url))
  if (req.mode === 'navigate') {
    const answer = page(req, url)
    event.waitUntil(answer.then(keepOfflinePage, () => {}))
    return event.respondWith(answer)
  }
  if (url.pathname.startsWith('/assets/')) event.respondWith(asset(req, url))
})

function keepOfflinePage() {
  const fresh = new Request('/offline.html', { cache: 'no-cache', signal: AbortSignal.timeout(6000) })
  return caches.open(OFFLINE).then((c) => c.add(fresh)).catch(() => {})
}

async function saved(url) {
  const hit = await caches.match(url.origin + url.pathname, { cacheName: SAVED })
  return hit || new Response('{"error":"not saved on this device"}', { status: 404, headers: { 'Content-Type': 'application/json' } })
}

let shellLookup = null

function shell() {
  if (!shellLookup) {
    const lookup = findShell().then((cache) => {
      if (!cache && shellLookup === lookup) shellLookup = null
      return cache
    })
    shellLookup = lookup
    setTimeout(() => {
      shellLookup = null
    }, 2000)
  }
  return shellLookup
}

async function findShell() {
  for (const name of (await caches.keys()).filter((k) => k.startsWith(SHELL)).reverse()) {
    const cache = await caches.open(name)
    if (await cache.match('/__ready')) return cache
  }
  return null
}

async function asset(req, url) {
  const cache = await shell()
  return (cache && (await cache.match(url.origin + url.pathname))) || fetch(req)
}

const SIGN_IN_RETURNS = ['/callback', '/mal/callback']

async function page(req, url) {
  const app = await shell()
  if (app && url.searchParams.has('offline')) return (await app.match('/')) || Response.error()
  if (url.pathname.startsWith('/api/') || SIGN_IN_RETURNS.includes(url.pathname)) return fetch(req)
  const ctl = new AbortController()
  const timer = setTimeout(() => ctl.abort(), 6000)
  try {
    const res = await fetch(req, { signal: ctl.signal })
    if ([502, 503, 504].includes(res.status)) throw new Error('The proxy answers, Yoru does not')
    if (app && [401, 403].includes(res.status) && url.pathname.startsWith('/saved')) throw new Error('Not let in')
    return res
  } catch {
    if (!app) return (await caches.match('/offline.html', { cacheName: OFFLINE })) || Response.error()
    if (url.pathname.startsWith('/saved')) return Response.redirect(`${url.pathname}?offline=1`, 302)
    const asked = url.pathname === '/' ? '' : `&to=${encodeURIComponent(url.pathname + url.search)}`
    return Response.redirect(`/saved?offline=1${asked}`, 302)
  } finally {
    clearTimeout(timer)
  }
}

self.addEventListener('pushsubscriptionchange', (event) => {
  const options = event.oldSubscription ? event.oldSubscription.options : null
  if (!options) return
  event.waitUntil(
    self.registration.pushManager
      .subscribe(options)
      .then((sub) =>
        fetch('/api/push/subscribe', {
          method: 'POST',
          credentials: 'include',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(sub.toJSON()),
        }),
      )
      .catch(() => {}),
  )
})

self.addEventListener('push', (event) => {
  let data = {}
  try {
    data = event.data ? event.data.json() : {}
  } catch {
    data = { notification: { title: 'Yoru', body: event.data ? event.data.text() : '' } }
  }
  const n = data.notification || {}
  const y = data.yoru || {}
  const shown = self.registration.showNotification(n.title || 'Yoru', {
    body: movedTo(y.newDate) || n.body,
    tag: n.tag,
    lang: n.lang,
    icon: '/icon-192.png',
    image: y.image || undefined,
    actions: (y.actions || []).filter((a) => ACTIONS[a]).map((a) => ({ action: a, title: ACTIONS[a].title })),
    data: { url: n.navigate || '/', animeId: y.animeId, episode: y.episode },
  })
  const badge = Number(n.app_badge)
  const badged = badge > 0 && self.navigator.setAppBadge ? self.navigator.setAppBadge(badge).catch(() => {}) : null
  event.waitUntil(Promise.all([shown, badged, tellWindows('notified')]))
})

function movedTo(unix) {
  const at = Number(unix) * 1000
  if (!(at > Date.now())) return ''
  const date = new Date(at)
  const day = at - Date.now() < 6 * 86_400_000 ? { weekday: 'short' } : { month: 'short', day: 'numeric' }
  return `Now ${date.toLocaleDateString(undefined, day)} ${date.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' })}`
}

const tellWindows = (type) =>
  self.clients
    .matchAll({ type: 'window', includeUncontrolled: true })
    .then((windows) => windows.forEach((w) => w.postMessage({ type })))
    .catch(() => {})

const ACTIONS = {
  download: {
    title: 'Download',
    path: '/api/download',
    body: (d) => ({ animeId: d.animeId, episode: d.episode }),
    done: (d) => `Episode ${d.episode} is in your downloads`,
    then: () => '/downloads',
  },
  upnext: {
    title: 'Up next',
    failed: "Couldn't add it to Up next",
    path: '/api/upnext',
    body: (d) => ({ animeId: d.animeId, episode: d.episode }),
    done: (d) => `Episode ${d.episode} is in Up next`,
  },
  follow: {
    title: 'Follow',
    path: (d) => `/api/anime/${d.animeId}/notify`,
    body: () => ({ on: true }),
    done: () => 'Following: new episodes will alert you',
  },
  plan: {
    title: 'Add to Plan to watch',
    path: '/api/status',
    failed: "Couldn't add it to Plan to watch",
    body: (d) => ({ animeId: d.animeId, status: 'PLANNING', onlyNew: true }),
    done: (d, answer) => (answer.status === 'PLANNING' ? 'Added to Plan to watch' : 'Already on your list'),
  },
}

const askYoru = (path, body) =>
  fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: body && JSON.stringify(body),
    signal: AbortSignal.timeout(10_000),
  })

async function markRead(tag) {
  const id = /^yoru-(\d+)$/.exec(tag || '')?.[1]
  if (!id) return
  await askYoru(`/api/notifications/read?id=${id}`).catch(() => {})
  await tellWindows('notified')
}

async function act(name, d, tag, alert) {
  const a = ACTIONS[name]
  const tell = (title, options) => self.registration.showNotification(title, { tag, icon: '/icon-192.png', ...options })
  const failed = (why) =>
    tell(alert?.title || 'Yoru', { body: `${a.failed || `Couldn't ${a.title.toLowerCase()}`}${why}`, data: d, actions: alert?.actions })
  let res
  try {
    res = await askYoru(typeof a.path === 'function' ? a.path(d) : a.path, a.body(d))
  } catch {
    return failed(". Can't reach Yoru. Try again when the PC is on.")
  }
  const answer = await res.json().catch(() => ({}))
  if (!res.ok) return failed(answer.error ? `: ${answer.error}` : '. Try again in a minute.')
  await tellWindows('acted')
  await markRead(tag)
  return tell('Yoru', { body: a.done(d, answer), data: { url: a.then ? a.then(d) : `/anime/${d.animeId}`, done: true } })
}

const answers = (w, message) =>
  new Promise((done) => {
    const { port1, port2 } = new MessageChannel()
    port1.onmessage = () => done(true)
    setTimeout(() => done(false), 1000)
    w.postMessage(message, [port2])
  })

async function show(url) {
  const windows = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const open = windows.find((w) => new URL(w.url).origin === new URL(url).origin)
  if (!open) return self.clients.openWindow(url)
  const focused = await open.focus().catch(() => open)
  if (await answers(focused, { type: 'open', url })) return
  await focused.navigate(url).catch(() => self.clients.openWindow(url))
}

self.addEventListener('notificationclick', (event) => {
  event.notification.close()
  const d = event.notification.data || {}
  if (ACTIONS[event.action] && d.animeId) {
    const { title, actions, tag } = event.notification
    event.waitUntil(act(event.action, d, tag, { title, actions }))
    return
  }
  event.waitUntil(Promise.all([show(new URL(d.url || '/', self.location.origin).href), markRead(event.notification.tag)]))
})
