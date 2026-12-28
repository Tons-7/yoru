import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { MutationCache, QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { createBrowserRouter, RouterProvider } from 'react-router-dom'
import './index.css'
import { App } from './App'
import { Toaster } from './components/Toaster'
import { toast } from './lib/toast'
import { watchRefreshes } from './lib/freshness'
import { forgetReload, reloadOnce, watchVersion } from './lib/version'
import { desktopNotifyWanted } from './lib/notifications'
import { beacon, offlineApp } from './lib/api'
import { registerWorker, resyncPush } from './lib/push'
import { listenForInstall, runningInstalled } from './lib/install'
import { openLinksOutside } from './lib/outsideLinks'
import { playingNow } from './lib/miniplayer'
import { refreshDownloads, refreshListState } from './lib/queries'
import { reach, watchReach } from './lib/reach'
import { restoreTheme } from './lib/theme'
import { startMotion } from './lib/motion'

restoreTheme()
startMotion()

const networkMode = ['localhost', '127.0.0.1', '[::1]'].includes(location.hostname) ? 'always' : 'online'

const client = new QueryClient({
  mutationCache: new MutationCache({
    onError: (error, _vars, _ctx, mutation) => {
      if (mutation.meta?.inline) return
      toast(error instanceof Error ? error.message : 'That did not work')
    },
  }),
  defaultOptions: {
    mutations: { networkMode },
    queries: {
      networkMode,
      staleTime: 60_000,
      refetchOnWindowFocus: true,
      refetchOnReconnect: true,
      retry: (failures, error) => {
        const { status = 0, body } = (error ?? {}) as { status?: number; body?: { anilistDown?: boolean } | null }
        if ((status >= 400 && status < 500) || body?.anilistDown) return false
        return failures < 2
      },
    },
  },
})

watchRefreshes(client)
watchVersion()
watchReach(() => {
  const busy = playingNow() ? ['play', 'stream', 'play-stage'] : []
  void client.refetchQueries({
    type: 'active',
    predicate: (q) => q.state.status === 'error' && !busy.includes(String(q.queryKey[0])),
  })
  void client.invalidateQueries({ queryKey: ['notifications'] })
})

window.addEventListener('vite:preloadError', () => {
  void reach.check().then((answered) => {
    if (answered && !playingNow()) reloadOnce()
  })
})
window.setTimeout(forgetReload, 30_000)

if (desktopNotifyWanted() || runningInstalled()) {
  void registerWorker()
    ?.then(() => resyncPush())
    .catch(() => {})
}
listenForInstall()
openLinksOutside()
navigator.serviceWorker?.addEventListener('message', (e: MessageEvent<{ type?: string; url?: string }>) => {
  if (e.data?.type === 'notified') void client.invalidateQueries({ queryKey: ['notifications'] })
  if (e.data?.type === 'acted') {
    refreshListState(client)
    refreshDownloads(client)
  }
  if (e.data?.type !== 'open' || typeof e.data.url !== 'string') return
  const to = new URL(e.data.url, location.origin)
  if (to.origin !== location.origin) return
  e.ports[0]?.postMessage('opened')
  if (offlineApp) return location.assign(to.href)
  if (to.href !== location.href) void router.navigate(to.pathname + to.search + to.hash)
})

const reported = new Set<string>()
const reportCrash = (error: unknown, info: { componentStack?: string }) => {
  console.error(error)
  const e = error instanceof Error ? error : new Error(String(error))
  if (reported.has(e.message) || reported.size > 20) return
  reported.add(e.message)
  beacon('/api/client-error', {
    message: e.message,
    stack: e.stack ?? '',
    componentStack: info.componentStack ?? '',
    path: location.pathname,
  })
}

const router = createBrowserRouter([{ path: '*', element: <App /> }])

createRoot(document.getElementById('root')!, { onCaughtError: reportCrash, onUncaughtError: reportCrash }).render(
  <StrictMode>
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
      <Toaster />
    </QueryClientProvider>
  </StrictMode>,
)
