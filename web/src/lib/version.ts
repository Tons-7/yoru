import { api } from './api'
import { playingNow } from './miniplayer'

const EVERY_MS = 60_000
const RELOADED_KEY = 'yoru.reloaded-for-update'

export function reloadOnce() {
  try {
    if (sessionStorage.getItem(RELOADED_KEY) === location.pathname) return
    sessionStorage.setItem(RELOADED_KEY, location.pathname)
  } catch {
    return
  }
  location.reload()
}

export function forgetReload() {
  try {
    sessionStorage.removeItem(RELOADED_KEY)
  } catch {}
}

export function watchVersion() {
  let seen = ''
  const ask = (first: boolean) =>
    api
      .get<{ version?: string }>('/api/health')
      .then((health) => {
        if (!health.version) return
        if (!seen) seen = health.version
        else if (!first && health.version !== seen && !playingNow() && !midTask()) window.location.reload()
      })
      .catch(() => {})
  void ask(true)
  const askWhenSeen = () => {
    if (document.visibilityState === 'visible') void ask(false)
  }
  window.setInterval(askWhenSeen, EVERY_MS)
  document.addEventListener('visibilitychange', askWhenSeen)
}

export function midTask(): boolean {
  if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"], [role="toolbar"]')) return true
  const typing = document.activeElement
  return (typing instanceof HTMLInputElement || typing instanceof HTMLTextAreaElement) && typing.value !== ''
}
