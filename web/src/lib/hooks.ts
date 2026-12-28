import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useRef, useState, useSyncExternalStore, type RefObject } from 'react'

export type CardSize = 'md' | 'lg' | 'xl' | '2xl'

export function useCardSize(card: RefObject<HTMLElement | null>): CardSize {
  const [size, setSize] = useState<CardSize>('md')
  useLayoutEffect(() => {
    const el = card.current
    if (!el) return
    let player: Element | null = null
    const measure = () => {
      if (!el.offsetParent) return
      if (player !== el.offsetParent) {
        if (player) watch.unobserve(player)
        player = el.offsetParent
        watch.observe(player)
      }
      const { clientWidth: width, clientHeight: height } = player
      setSize(
        width >= 1500 && height >= 850 ? '2xl' : width >= 1100 && height >= 600 ? 'xl' : width >= 700 && height >= 400 ? 'lg' : 'md',
      )
    }
    const watch = new (el.ownerDocument.defaultView ?? window).ResizeObserver(measure)
    watch.observe(el)
    measure()
    return () => watch.disconnect()
  }, [card])
  return size
}

export function useHeldData<T>(mutation: { data?: T; isPending: boolean }): T | undefined {
  const [last, setLast] = useState(mutation.data)
  if (mutation.data !== undefined && mutation.data !== last) setLast(mutation.data)
  return mutation.data ?? (mutation.isPending ? last : undefined)
}

export function useClampPage(empty: boolean, page: number, total: number | undefined, perPage: number, onPage: (page: number) => void) {
  const move = useEffectEvent(onPage)
  useEffect(() => {
    if (empty && page > 1 && total !== undefined) move(Math.max(1, Math.min(page - 1, Math.ceil(total / perPage))))
  }, [empty, page, total, perPage])
}

export function focusBeside(pressed: HTMLElement, selector: string, root: ParentNode | null | undefined, fallback?: () => void) {
  if (document.activeElement !== pressed) return
  const all = [...(root?.querySelectorAll<HTMLElement>(selector) ?? [])]
  const at = all.indexOf(pressed)
  const beside = at < 0 ? undefined : (all[at + 1] ?? all[at - 1])
  if (beside) beside.focus()
  else fallback?.()
}

export function useModalFocus<T extends HTMLElement>(ref: React.RefObject<T | null>, open = true, tabbed?: React.RefObject<boolean>) {
  useEffect(() => {
    if (!open) return
    const opener = document.activeElement as HTMLElement | null
    const focusables = () =>
      Array.from(
        ref.current?.querySelectorAll<HTMLElement>(
          'button:not([disabled]), a[href], input:not([disabled]), select, textarea, iframe, [tabindex]:not([tabindex="-1"])',
        ) ?? [],
      ).filter((el) => el.tabIndex >= 0)
    let panel = ref.current
    let frame = 0
    const focused = () => (ref.current?.ownerDocument ?? document).activeElement
    const focusIn = (tries: number) => {
      if (ref.current?.contains(focused())) {
        panel = ref.current
        return
      }
      const marked = ref.current?.querySelector<HTMLElement>('[data-autofocus]')
      const first = marked ?? focusables()[0]
      if (first) {
        panel = ref.current
        first.focus(marked || tabbed?.current ? undefined : { focusVisible: false })
      } else if (tries > 0) {
        frame = requestAnimationFrame(() => focusIn(tries - 1))
      }
    }
    focusIn(5)

    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Tab') return
      const items = focusables()
      if (items.length === 0) return
      const first = items[0]
      const last = items[items.length - 1]
      if (e.shiftKey && focused() === first) {
        e.preventDefault()
        last.focus()
      } else if (!e.shiftKey && focused() === last) {
        e.preventDefault()
        first.focus()
      }
    }
    let pointed = false
    const onInput = (e: Event) => {
      pointed = e.type === 'pointerdown'
    }
    const docs = new Set([document, ref.current?.ownerDocument ?? document])
    for (const doc of docs) {
      doc.addEventListener('keydown', onKey)
      doc.addEventListener('keydown', onInput, true)
      doc.addEventListener('pointerdown', onInput, true)
    }
    return () => {
      cancelAnimationFrame(frame)
      for (const doc of docs) {
        doc.removeEventListener('keydown', onKey)
        doc.removeEventListener('keydown', onInput, true)
        doc.removeEventListener('pointerdown', onInput, true)
      }
      const now = document.activeElement
      if (!now || now === document.body || panel?.contains(now)) opener?.focus?.(pointed ? { focusVisible: false } : undefined)
    }
  }, [ref, open, tabbed])
}

export function useFocusBack(asking: boolean) {
  const opener = useRef<HTMLButtonElement>(null)
  const was = useRef(asking)
  useEffect(() => {
    const now = document.activeElement
    if (was.current && !asking && (!now || now === document.body)) opener.current?.focus({ preventScroll: true })
    was.current = asking
  }, [asking])
  return opener
}

export function focusOpener(box: HTMLElement | null) {
  const at = box?.ownerDocument.activeElement
  const opener = box?.querySelector<HTMLElement>('[aria-expanded="true"]')
  if (at && at !== opener && box?.contains(at)) opener?.focus({ preventScroll: true })
}

function swallowTap(doc: Document) {
  const stop = (e: Event) => {
    e.preventDefault()
    e.stopPropagation()
    done()
  }
  let timer = 0
  const lifted = () => {
    window.clearTimeout(timer)
    timer = window.setTimeout(done, 400)
  }
  const done = () => {
    window.clearTimeout(timer)
    doc.removeEventListener('click', stop, true)
    doc.removeEventListener('touchstart', done, true)
    doc.removeEventListener('touchend', lifted, true)
    doc.removeEventListener('touchcancel', done, true)
  }
  doc.addEventListener('click', stop, true)
  doc.addEventListener('touchstart', done, true)
  doc.addEventListener('touchend', lifted, true)
  doc.addEventListener('touchcancel', done, true)
}

export function useDismiss<T extends HTMLElement>(onClose: () => void, active = true, eatTap = false) {
  const ref = useRef<T>(null)
  const close = useEffectEvent(onClose)

  useEffect(() => {
    if (!active) return
    const layer = Symbol()
    dismissLayers.push(layer)
    function outside(target: Node | null) {
      if (!ref.current || ref.current.contains(target)) return false
      const portal = target && 'closest' in target ? (target as Element).closest('[data-portal-menu]') : null
      return !portal || portal.contains(ref.current)
    }
    function onPointer(e: MouseEvent | TouchEvent) {
      if (!outside(e.target as Node | null)) return
      if (eatTap && e.type === 'touchstart') swallowTap((e.target as Node).ownerDocument ?? document)
      close()
    }
    const onHistory = () => close()
    outsideLayers.add(outside)
    function onKey(e: KeyboardEvent) {
      if (e.key !== 'Escape' || dismissLayers.at(-1) !== layer) return
      e.preventDefault()
      close()
    }
    const docs = new Set([document, ref.current?.ownerDocument ?? document])
    for (const doc of docs) {
      doc.addEventListener('mousedown', onPointer)
      doc.addEventListener('touchstart', onPointer)
      doc.addEventListener('keydown', onKey)
    }
    const Watcher = (window as { CloseWatcher?: new () => { onclose: (() => void) | null; destroy: () => void } }).CloseWatcher
    const back = Watcher ? new Watcher() : null
    if (back) back.onclose = () => close()
    window.addEventListener('popstate', onHistory)
    return () => {
      back?.destroy()
      window.removeEventListener('popstate', onHistory)
      dismissLayers.splice(dismissLayers.indexOf(layer), 1)
      outsideLayers.delete(outside)
      for (const doc of docs) {
        doc.removeEventListener('mousedown', onPointer)
        doc.removeEventListener('touchstart', onPointer)
        doc.removeEventListener('keydown', onKey)
      }
    }
  }, [active, eatTap])

  return ref
}

const dismissLayers: symbol[] = []
const outsideLayers = new Set<(target: Node | null) => boolean>()

export function pressCloses(target: EventTarget | null) {
  for (const outside of outsideLayers) if (outside(target as Node | null)) return true
  return false
}

export function useEscapeLayer(on: boolean, onEscape: () => void, skip?: () => boolean) {
  const escape = useEffectEvent(onEscape)
  const skipping = useEffectEvent(() => skip?.() ?? false)
  useEffect(() => {
    if (!on) return
    const layer = Symbol()
    dismissLayers.push(layer)
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented || dismissLayers.at(-1) !== layer || skipping()) return
      e.preventDefault()
      escape()
    }
    const pip = (window as { documentPictureInPicture?: EventTarget & { window: Window | null } }).documentPictureInPicture
    let floating: Window | null = null
    const follow = () => {
      floating?.removeEventListener('keydown', onKey, true)
      floating = pip?.window ?? null
      floating?.addEventListener('keydown', onKey, true)
    }
    window.addEventListener('keydown', onKey, true)
    follow()
    pip?.addEventListener('enter', follow)
    return () => {
      window.removeEventListener('keydown', onKey, true)
      floating?.removeEventListener('keydown', onKey, true)
      pip?.removeEventListener('enter', follow)
      dismissLayers.splice(dismissLayers.indexOf(layer), 1)
    }
  }, [on])
}

export function menuItems(menu: HTMLElement | null): HTMLElement[] {
  return [...(menu?.querySelectorAll<HTMLElement>('[role^="menuitem"]') ?? [])].filter((el) => el.offsetParent !== null)
}

export function walkOptions(e: React.KeyboardEvent<HTMLElement>) {
  walk(e, [...e.currentTarget.querySelectorAll<HTMLElement>('[role="option"]')])
}

export function walkRadios(e: React.KeyboardEvent<HTMLElement>) {
  const all = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]')]
  const at = all.indexOf(e.currentTarget.ownerDocument.activeElement as HTMLElement)
  const step = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0
  if (!step || at < 0) return
  e.preventDefault()
  const next = all[(at + step + all.length) % all.length]
  next.focus()
  next.click()
}

export function walkMenu(e: React.KeyboardEvent<HTMLElement>) {
  walk(e, menuItems(e.currentTarget))
}

function walk(e: React.KeyboardEvent<HTMLElement>, all: HTMLElement[]) {
  const at = all.indexOf(e.currentTarget.ownerDocument.activeElement as HTMLElement)
  const moves: Record<string, number | undefined> = { ArrowDown: at + 1, ArrowUp: Math.max(at, 0) - 1, Home: 0, End: -1 }
  const to = moves[e.key]
  if (to === undefined || all.length === 0) return
  e.preventDefault()
  all[(to + all.length) % all.length].focus()
}

export function useMenuButton() {
  const [open, setOpen] = useState(false)
  const trigger = useRef<HTMLButtonElement>(null)
  const menu = useRef<HTMLDivElement>(null)
  const byKey = useRef(false)
  const close = useCallback(() => {
    if (menu.current?.contains(menu.current.ownerDocument.activeElement)) trigger.current?.focus()
    setOpen(false)
  }, [])
  useEffect(() => {
    if (open && byKey.current) menuItems(menu.current)[0]?.focus()
  }, [open])
  useEffect(() => {
    const panel = menu.current
    if (!open || !panel) return
    const onLeave = (e: FocusEvent) => {
      const to = e.relatedTarget as Node | null
      if (to && !panel.contains(to) && !trigger.current?.contains(to)) setOpen(false)
    }
    panel.addEventListener('focusout', onLeave)
    return () => panel.removeEventListener('focusout', onLeave)
  }, [open])
  const toggle = useCallback(
    (e: React.MouseEvent) => {
      byKey.current = e.detail === 0
      if (open) close()
      else setOpen(true)
    },
    [open, close],
  )
  return { open, close, toggle, trigger, menu }
}

export function useAnchorBox<T extends HTMLElement>(trigger: React.RefObject<T | null>, open: boolean) {
  const [box, setBox] = useState<DOMRect>()
  useLayoutEffect(() => {
    if (!open) return
    const measure = () => {
      const next = trigger.current?.getBoundingClientRect()
      setBox((prev) =>
        prev && next && prev.top === next.top && prev.left === next.left && prev.width === next.width && prev.height === next.height
          ? prev
          : next,
      )
    }
    let frame = 0
    const soon = () => {
      if (!frame) frame = requestAnimationFrame(() => {
        frame = 0
        measure()
      })
    }
    measure()
    window.addEventListener('resize', soon)
    window.addEventListener('scroll', soon, { capture: true, passive: true })
    return () => {
      cancelAnimationFrame(frame)
      window.removeEventListener('resize', soon)
      window.removeEventListener('scroll', soon, { capture: true })
      setBox(undefined)
    }
  }, [trigger, open])
  return open ? box : undefined
}

export function useRoomAbove(anchor: React.RefObject<HTMLElement | null>, open: boolean, view: Window = window) {
  const [room, setRoom] = useState<number>()
  useLayoutEffect(() => {
    const measure = () => {
      const el = anchor.current
      if (!el) return
      const doc = el.ownerDocument
      const header = doc.fullscreenElement ? 0 : (doc.querySelector('header')?.getBoundingClientRect().bottom ?? 0)
      setRoom(Math.max(120, el.getBoundingClientRect().top - Math.max(0, header) - 12))
    }
    if (!open) return
    measure()
    view.addEventListener('resize', measure)
    return () => view.removeEventListener('resize', measure)
  }, [anchor, open, view])
  return open ? room : undefined
}

export function useMediaQuery(query: string): boolean {
  const list = mediaList(query)
  const subscribe = useCallback(
    (changed: () => void) => {
      list.addEventListener('change', changed)
      return () => list.removeEventListener('change', changed)
    },
    [list],
  )
  return useSyncExternalStore(subscribe, () => list.matches)
}

export const useSidewaysPhone = () => useMediaQuery('(pointer: coarse) and (orientation: landscape) and (max-height: 32rem)')

const mediaLists = new Map<string, MediaQueryList>()

function mediaList(query: string): MediaQueryList {
  let list = mediaLists.get(query)
  if (!list) {
    list = window.matchMedia(query)
    mediaLists.set(query, list)
  }
  return list
}

export function useDocumentTitle(title?: string) {
  useEffect(() => {
    if (!title) return
    document.title = `${title} · Yoru`
    return () => {
      document.title = 'Yoru'
    }
  }, [title])
}

export function useDebounced<T>(value: T, delay = 300): T {
  const [debounced, setDebounced] = useState(value)
  useEffect(() => {
    const id = setTimeout(() => setDebounced(value), delay)
    return () => clearTimeout(id)
  }, [value, delay])
  return debounced
}

export function useSwipeDown(onClose: () => void) {
  const [drop, setDrop] = useState(0)
  const [dragging, setDragging] = useState(false)
  const stopDrag = useRef<(() => void) | null>(null)
  useEffect(() => () => stopDrag.current?.(), [])

  const start = (e: React.PointerEvent) => {
    if (e.button !== 0) return
    const from = e.clientY
    const began = e.timeStamp
    let moved = 0
    const onMove = (ev: PointerEvent) => {
      moved = Math.max(0, ev.clientY - from)
      setDrop(moved)
    }
    const stop = () => {
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onEnd)
      window.removeEventListener('pointercancel', onEnd)
      stopDrag.current = null
      setDragging(false)
    }
    const onEnd = (ev: PointerEvent) => {
      stop()
      const flick = ev.type === 'pointerup' && ev.timeStamp - began < 300 && moved > 30
      if (moved > 80 || flick) onClose()
      else setDrop(0)
    }
    stopDrag.current = stop
    setDrop(0)
    setDragging(true)
    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onEnd)
    window.addEventListener('pointercancel', onEnd)
  }

  return { drop, dragging, start }
}
