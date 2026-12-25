import { useLayoutEffect, useRef, useState, useSyncExternalStore, type MouseEvent, type PointerEvent as ReactPointerEvent } from 'react'
import { focusManager } from '@tanstack/react-query'
import { readKey, writeKey } from './storage'

let video: HTMLVideoElement | null = null
const listeners = new Set<() => void>()
const emit = () => listeners.forEach((l) => l())

export function attachVideo(v: HTMLVideoElement | null) {
  if (video === v) return
  for (const type of ['play', 'pause', 'ended']) {
    video?.removeEventListener(type, emit)
    v?.addEventListener(type, emit)
  }
  video = v
  emit()
}

export function detachVideo(v: HTMLVideoElement | null) {
  if (video === v) attachVideo(null)
}

const playing = () => !!video && !video.paused && !video.ended

let minimized = false

export function minimize() {
  minimized = true
}

export function unminimize() {
  minimized = false
}

let floating = false

export function setFloating(on: boolean) {
  floating = on
  focusManager.setFocused(on ? true : undefined)
  emit()
}

export function useFloating(): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => floating,
  )
}

let tv: { playing: boolean; toggle: () => void } | null = null

export const playingNow = () => playing() || minimized || floating || !!tv

export const currentVideo = () => video

export function useCurrentVideo(): HTMLVideoElement | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    currentVideo,
  )
}

export function usePlayingNow(): boolean {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => (tv ? tv.playing : playing()),
  )
}

export function setTV(next: typeof tv) {
  tv = next
  emit()
}

export function togglePlay() {
  if (tv) return tv.toggle()
  if (!video) return
  if (video.paused) void video.play().catch(() => {})
  else video.pause()
}

export type Corner = 'tl' | 'tr' | 'bl' | 'br'
const CORNER_KEY = 'yoru.mini.corner'

function savedCorner(key: string, fallback: Corner): Corner {
  const c = readKey(key)
  return c === 'tl' || c === 'tr' || c === 'bl' || c === 'br' ? c : fallback
}

let miniAt: Corner | null = null

export function tellMiniCorner(next: Corner | null) {
  if (miniAt === next) return
  miniAt = next
  emit()
}

export function useMiniCorner(): Corner | null {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l)
      return () => listeners.delete(l)
    },
    () => miniAt,
  )
}

export function useDockDrag(on: boolean, key = CORNER_KEY, fallback: Corner = 'br') {
  const [corner, setCorner] = useState<Corner>(() => savedCorner(key, fallback))
  const [drops, setDrops] = useState(0)
  const ref = useRef<HTMLDivElement>(null)
  const from = useRef<DOMRect | null>(null)
  const moved = useRef(false)

  useLayoutEffect(() => {
    const el = ref.current
    const was = from.current
    from.current = null
    if (!el) return
    if (!on || !was) {
      el.style.transform = el.style.transition = el.style.willChange = ''
      return
    }
    el.style.transition = 'none'
    el.style.transform = ''
    const now = el.getBoundingClientRect()
    el.style.transform = `translate(${was.left - now.left}px, ${was.top - now.top}px)`
    el.getBoundingClientRect()
    el.style.transition = 'transform 280ms cubic-bezier(0.2, 0.8, 0.2, 1)'
    el.style.transform = ''
    const done = () => (el.style.willChange = el.style.transition = '')
    el.addEventListener('transitionend', done, { once: true })
    return () => el.removeEventListener('transitionend', done)
  }, [on, corner, drops])

  const onPointerDownCapture = (e: ReactPointerEvent<HTMLDivElement>) => {
    const el = ref.current
    moved.current = false
    if (!on || !el || e.button !== 0 || !el.contains(e.target as Node)) return
    const sx = e.clientX
    const sy = e.clientY
    const now = getComputedStyle(el).transform
    const at = new DOMMatrix(now === 'none' ? undefined : now)
    const move = (ev: PointerEvent) => {
      const dx = ev.clientX - sx
      const dy = ev.clientY - sy
      if (!moved.current && Math.hypot(dx, dy) < 8) return
      if (!moved.current) {
        el.style.transition = 'none'
        el.style.willChange = 'transform'
      }
      moved.current = true
      el.style.transform = `translate3d(${at.m41 + dx}px, ${at.m42 + dy}px, 0)`
    }
    const up = () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', up)
      if (!moved.current) return
      const r = el.getBoundingClientRect()
      const next: Corner = `${r.top + r.height / 2 < innerHeight / 2 ? 't' : 'b'}${r.left + r.width / 2 < innerWidth / 2 ? 'l' : 'r'}`
      from.current = r
      setCorner(next)
      setDrops((n) => n + 1)
      writeKey(key, next)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', up)
  }

  const onClickCapture = (e: MouseEvent) => {
    if (!on || !moved.current) return
    moved.current = false
    e.preventDefault()
    e.stopPropagation()
  }

  return { corner, ref, onPointerDownCapture, onClickCapture }
}
