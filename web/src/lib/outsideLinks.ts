import { api } from './api'

const KEY = 'yoru.window'

function ownWindow(): boolean {
  const here = new URL(location.href)
  const marked = here.searchParams.has('window')
  if (marked) {
    here.searchParams.delete('window')
    history.replaceState(history.state, '', here)
  }
  try {
    if (marked) sessionStorage.setItem(KEY, '1')
    return sessionStorage.getItem(KEY) === '1'
  } catch {
    return marked
  }
}

export function openLinksOutside() {
  if (!ownWindow()) return
  const open = (e: MouseEvent) => {
    if (e.defaultPrevented || e.button > 1 || !(e.target instanceof Element)) return
    const link = e.target.closest<HTMLAnchorElement>('a[href]')
    if (!link || link.hasAttribute('download') || !/^https?:$/.test(link.protocol) || link.origin === location.origin) return
    e.preventDefault()
    const url = link.href
    api.post('/api/open-link', { url }).catch(() => window.open(url, '_blank', 'noopener'))
  }
  document.addEventListener('click', open)
  document.addEventListener('auxclick', open)
}
