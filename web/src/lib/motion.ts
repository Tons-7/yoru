import { useEffect, useEffectEvent, useLayoutEffect, useRef, type RefObject } from 'react'

const EASE_IN = 'cubic-bezier(0.3, 0, 1, 1)'
const EASE_OUT = 'cubic-bezier(0.05, 0.7, 0.1, 1)'
const EASE_BOTH = 'cubic-bezier(0.2, 0, 0, 1)'
const POP = 'cubic-bezier(0.3, 1.5, 0.5, 1)'

const LAYERS = '.animate-rise, .animate-sheet, .animate-fade-in'
const MANY = 6
const HEAVY = 3000
const BURST_MS = 50
const GLIDE_MS = 280
const GLIDE_WAIT_MS = 1500

const still = () => window.matchMedia('(prefers-reduced-motion: reduce)').matches

const FLAT: Keyframe = {
  minHeight: '0px',
  paddingTop: '0px',
  paddingBottom: '0px',
  marginTop: '0px',
  borderTopWidth: '0px',
  borderBottomWidth: '0px',
  height: '0px',
  opacity: 0,
}

function gapAfter(el: HTMLElement) {
  const parent = el.parentElement
  const look = parent && getComputedStyle(parent)
  return look && /flex|grid/.test(look.display) ? parseFloat(look.rowGap) || 0 : 0
}

const clips = new WeakMap<HTMLElement, { was: string; runs: Set<Animation> }>()

function clipped(el: HTMLElement, frames: Keyframe[], options: KeyframeAnimationOptions) {
  const clip = clips.get(el) ?? { was: el.style.overflow, runs: new Set<Animation>() }
  if (!clip.runs.size) {
    clips.set(el, clip)
    el.style.overflow = /auto|scroll|hidden/.test(getComputedStyle(el).overflow) ? 'hidden' : 'clip'
  }
  const run = el.animate(frames, options)
  clip.runs.add(run)
  const done = () => {
    if (!clip.runs.delete(run) || clip.runs.size) return
    clips.delete(el)
    el.style.overflow = clip.was
  }
  run.addEventListener('finish', done)
  run.addEventListener('cancel', done)
  return run
}

export const moving = (el: Element) => el.getAnimations().some((run) => run.playState === 'running')

export function whenStill(el: HTMLElement, then: () => void) {
  const runs = el.getAnimations().filter((run) => run.playState === 'running')
  if (!runs.length) return then()
  void Promise.allSettled(runs.map((run) => run.finished)).then(() => {
    if (el.isConnected) whenStill(el, then)
  })
}

const scrolls = new WeakMap<Element, { top: number; left: number }>()

function noteScroll(e: Event) {
  if (e.target instanceof Element) scrolls.set(e.target, { top: e.target.scrollTop, left: e.target.scrollLeft })
}

function keepScroll(root: HTMLElement) {
  for (const el of [root, ...root.querySelectorAll('*')]) {
    const at = scrolls.get(el)
    if (at && (at.top || at.left)) el.scrollTo({ ...at, behavior: 'instant' })
  }
}

function inView(el: HTMLElement) {
  const box = el.getBoundingClientRect()
  return Math.min(el.offsetHeight, Math.max(0, window.innerHeight - box.top) + 40)
}

const flat = (el: HTMLElement): Keyframe => ({ ...FLAT, marginBottom: `${-gapAfter(el)}px` })

function keepFocusShown(el: HTMLElement, run: Animation) {
  const page = el.ownerDocument
  let box = el.parentElement
  while (box && !/auto|scroll/.test(getComputedStyle(box).overflowY)) box = box.parentElement
  if (!box || box === page.body || box === page.documentElement) return
  const list = box
  const show = () => {
    const focused = page.activeElement
    if (focused && el.contains(focused)) {
      const under = focused.getBoundingClientRect().bottom + 8 - list.getBoundingClientRect().bottom
      if (under > 0) list.scrollBy({ top: under, behavior: 'instant' })
    }
    if (run.playState === 'running') requestAnimationFrame(show)
  }
  requestAnimationFrame(show)
}

function openRow(el: HTMLElement) {
  if (!el.offsetHeight) return
  const height = inView(el)
  keepFocusShown(el, clipped(el, [flat(el), { height: `${height}px` }], { duration: 220, easing: EASE_BOTH }))
}

function closeRow(el: HTMLElement) {
  if (!el.offsetHeight) return null
  const height = inView(el)
  return clipped(el, [{ height: `${height}px` }, flat(el)], { duration: 180, easing: EASE_BOTH, fill: 'forwards' })
}

function openChip(el: HTMLElement) {
  el.animate([{ transform: 'scale(0.4)', opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 260, easing: POP })
}

function closeChip(el: HTMLElement) {
  const width = el.offsetWidth
  const gap = parseFloat(getComputedStyle(el.parentElement ?? el).columnGap) || 0
  return clipped(
    el,
    [
      { width: `${width}px`, opacity: 1, transform: 'none' },
      { width: '0px', paddingLeft: '0px', paddingRight: '0px', marginRight: `${-gap}px`, opacity: 0, transform: 'scale(0.6)' },
    ],
    { duration: 180, easing: EASE_BOTH, fill: 'forwards' },
  )
}

function openSide(el: HTMLElement) {
  const inner = el.firstElementChild
  if (!inner) return
  clipped(el, [{}, {}], { duration: GLIDE_MS })
  inner.animate([{ transform: 'translateX(100%)' }, { transform: 'none' }], { duration: GLIDE_MS, easing: EASE_BOTH })
}

function closeSide(el: HTMLElement) {
  const width = el.offsetWidth
  Object.assign(el.style, {
    position: 'fixed',
    top: '0px',
    left: `${document.documentElement.clientWidth - width}px`,
    width: `${width}px`,
    height: '100dvh',
    overflow: 'clip',
  })
  return (
    el.firstElementChild?.animate([{ transform: 'none' }, { transform: 'translateX(100%)' }], {
      duration: GLIDE_MS,
      easing: EASE_BOTH,
      fill: 'forwards',
    }) ?? null
  )
}

function bump(el: HTMLElement) {
  el.animate([{ transform: 'translateY(55%)', opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 180, easing: EASE_OUT })
}

function enter(el: HTMLElement) {
  switch (el.dataset.grow) {
    case 'row':
      return openRow(el)
    case 'chips':
      openRow(el)
      return el.querySelectorAll<HTMLElement>('[data-grow="chip"]').forEach(openChip)
    case 'chip':
      return openChip(el)
    case 'side':
      return openSide(el)
    case 'bump':
      return bump(el)
    default:
  }
}

function closeLayer(el: HTMLElement) {
  const docked = el.classList.contains('sm:animate-fade-in') && window.matchMedia('(min-width: 40rem)').matches
  if (el.classList.contains('animate-sheet') && !docked)
    return el.animate([{}, { transform: 'translateY(100%)' }], { duration: 200, easing: EASE_IN, fill: 'forwards' })
  if (el.classList.contains('animate-rise'))
    return el.animate([{}, { opacity: 0, transform: 'translateY(4px) scale(0.985)' }], { duration: 140, easing: EASE_IN, fill: 'forwards' })
  return el.animate([{}, { opacity: 0 }], { duration: 160, easing: EASE_IN, fill: 'forwards' })
}

const floats = (el: HTMLElement) => [...el.classList].some((name) => /(^|:)(fixed|absolute)$/.test(name))

function hush(root: HTMLElement) {
  for (const el of [root, ...root.querySelectorAll('*')]) {
    for (const name of el.getAttributeNames()) {
      if ((name.startsWith('data-') && name !== 'data-confirm-note') || ['id', 'name', 'role', 'aria-label', 'aria-modal', 'aria-live'].includes(name)) el.removeAttribute(name)
    }
  }
  root.dataset.gone = ''
  root.ariaHidden = 'true'
  root.inert = true
}

function leave(node: HTMLElement, parent: Node, next: Node | null) {
  const kind = node.dataset.grow
  const layers = kind || !floats(node) ? [] : [node, ...node.querySelectorAll<HTMLElement>(LAYERS)].filter((el) => el.matches(LAYERS))
  if (kind === 'bump' || (!kind && layers.length === 0)) return
  if (!parent.isConnected || (next && next.parentNode !== parent)) return
  if (node.querySelector('video') || node.getElementsByTagName('*').length > HEAVY) return
  node.querySelectorAll('iframe').forEach((frame) => frame.remove())
  hush(node)
  parent.insertBefore(node, next)
  keepScroll(node)
  const runs = (
    kind === 'side'
      ? [closeSide(node)]
      : kind === 'chip'
        ? [closeChip(node)]
        : kind
          ? [closeRow(node)]
          : layers.map(closeLayer)
  ).filter((run) => run !== null)
  void Promise.allSettled(runs.map((run) => run.finished)).then(() => node.remove())
}

export function startMotion() {
  if (!('animate' in Element.prototype)) return
  const lately = new WeakMap<Node, number>()
  const watch = new MutationObserver((records) => {
    if (document.hidden || still()) return
    const added = new Map<Node, HTMLElement[]>()
    const removed = new Map<Node, number>()
    const gone: Array<{ node: HTMLElement; parent: Node; next: Node | null }> = []
    const moved = new Set<Node>()
    for (const record of records) {
      for (const node of record.removedNodes) {
        if (!(node instanceof HTMLElement) || node.dataset.gone !== undefined) continue
        moved.add(node)
        if (node.isConnected) continue
        removed.set(record.target, (removed.get(record.target) ?? 0) + 1)
        gone.push({ node, parent: record.target, next: record.nextSibling })
      }
      for (const node of record.addedNodes) {
        if (!(node instanceof HTMLElement) || !node.dataset.grow || !node.isConnected || moved.has(node)) continue
        added.set(record.target, [...(added.get(record.target) ?? []), node])
      }
    }
    for (const { node, parent, next } of gone.toReversed()) if ((removed.get(parent) ?? 0) <= MANY) leave(node, parent, next)
    const now = performance.now()
    for (const [parent, nodes] of added) {
      const burst = now - (lately.get(parent) ?? -BURST_MS) < BURST_MS
      lately.set(parent, now)
      if (!burst && nodes.length <= MANY) nodes.forEach(enter)
    }
  })
  watch.observe(document.documentElement, { childList: true, subtree: true })
  document.addEventListener('scroll', noteScroll, { capture: true, passive: true })
}

export function useFold(ref: RefObject<HTMLElement | null>, open: boolean, display: string, onClosed?: () => void) {
  const was = useRef(open)
  const closed = useEffectEvent(() => onClosed?.())
  useLayoutEffect(() => {
    const el = ref.current
    if (was.current === open) return
    was.current = open
    if (!el || still()) return open ? undefined : closed()
    if (open) return openRow(el)
    el.style.display = display
    const run = closeRow(el)
    const hide = () => {
      el.style.display = ''
      run?.cancel()
    }
    if (!run) {
      hide()
      return closed()
    }
    run.addEventListener('finish', () => {
      hide()
      closed()
    })
    return hide
  }, [ref, open, display])
}

export function useSmoothHeight(ref: RefObject<HTMLElement | null>, open: boolean) {
  const last = useRef<{ open: boolean; height: number; run?: Animation } | null>(null)
  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const before = last.current
    const from = before?.run?.playState === 'running' ? el.offsetHeight : before?.height
    before?.run?.cancel()
    const height = el.offsetHeight
    last.current = { open, height }
    if (!before || before.open === open || from === height || still()) return
    last.current.run = clipped(el, [{ height: `${from}px` }, { height: `${height}px` }], { duration: 220, easing: EASE_BOTH })
  }, [ref, open])
  useEffect(() => {
    const el = ref.current
    if (!el) return
    const sized = new ResizeObserver(() => {
      if (last.current && !moving(el)) last.current.height = el.offsetHeight
    })
    sized.observe(el)
    return () => sized.disconnect()
  }, [ref, open])
}

export function useGlide(ref: RefObject<HTMLElement | null>, place: string) {
  const before = useRef<{ box: DOMRect; at: number } | null>(null)
  const was = useRef(place)
  useEffect(() => {
    const note = () => {
      if (ref.current) before.current = { box: ref.current.getBoundingClientRect(), at: performance.now() }
    }
    const kinds = ['pointerdown', 'click', 'keydown', 'popstate']
    for (const kind of kinds) window.addEventListener(kind, note, true)
    return () => {
      for (const kind of kinds) window.removeEventListener(kind, note, true)
    }
  }, [ref])
  useLayoutEffect(() => {
    if (was.current === place) return
    was.current = place
    const el = ref.current
    const from = before.current
    if (!el || !from || performance.now() - from.at > GLIDE_WAIT_MS || document.fullscreenElement || still()) return
    const frames = (): Keyframe[] | null => {
      const to = el.getBoundingClientRect()
      if (!to.width || !from.box.width) return null
      const scale = from.box.width / to.width
      const dx = from.box.left - to.left
      const dy = from.box.top - to.top
      if (Math.abs(scale - 1) < 0.01 && Math.hypot(dx, dy) < 2) return null
      return [
        { transformOrigin: '0 0', zIndex: 40, transform: `translate(${dx}px, ${dy}px) scale(${scale})` },
        { transformOrigin: '0 0', zIndex: 40, transform: 'none' },
      ]
    }
    const first = frames()
    if (!first) return
    const run = el.animate(first, { duration: GLIDE_MS, easing: EASE_BOTH })
    const follow = () => {
      if (!(run.effect instanceof KeyframeEffect)) return
      run.effect.setKeyframes(null)
      run.effect.setKeyframes(frames())
    }
    window.addEventListener('scroll', follow, { passive: true })
    const done = () => window.removeEventListener('scroll', follow)
    run.addEventListener('finish', done)
    return () => {
      done()
      run.cancel()
    }
  }, [ref, place])
}

export function useAsideGlide(
  shell: RefObject<HTMLElement | null>,
  aside: RefObject<HTMLElement | null>,
  staged: boolean,
  open: boolean,
  fill: boolean,
) {
  const was = useRef({ staged, open })
  useLayoutEffect(() => {
    const before = was.current
    was.current = { staged, open }
    if (!staged || !before.staged || before.open === open) return
    glidePicture(shell.current, aside.current?.offsetWidth ?? 0, open, fill)
  }, [shell, aside, staged, open, fill])
}

function glidePicture(root: HTMLElement | null, side: number, open: boolean, fill: boolean) {
  if (!root || !side || still()) return
  const video = root.querySelector('video')
  const { clientWidth: now, clientHeight: height } = root
  const before = open ? now + side : now - side
  const ratio = video?.videoWidth && video.videoHeight ? video.videoWidth / video.videoHeight : 16 / 9
  const picture = (width: number) => (fill ? Math.max(width, height * ratio) : Math.min(width, height * ratio))
  const from = `translateX(${(before - now) / 2}px) scale(${picture(before) / picture(now)})`
  for (const el of root.querySelectorAll(':scope > video, :scope > canvas, canvas.JASSUB, canvas.PGS'))
    el.animate([{ transform: from }, { transform: 'none' }], { duration: GLIDE_MS, easing: EASE_BOTH })
}
