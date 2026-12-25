import { useEffect, useState } from 'react'

const COMMON_RATES = [48, 50, 60, 72, 75, 90, 100, 120, 144, 155, 160, 165, 170, 175, 180, 185, 200, 240, 280, 288, 300, 360, 390, 480, 500, 540]

function nearestRate(hz: number): number {
  const near = COMMON_RATES.reduce((a, b) => (Math.abs(b - hz) < Math.abs(a - hz) ? b : a))
  return Math.abs(near - hz) / hz < 0.04 ? near : Math.round(hz)
}

const VIDEO_RATES = [24000 / 1001, 24, 25, 30000 / 1001, 30, 48000 / 1001, 48, 50, 60000 / 1001, 60]

export function nearestVideoRate(fps: number): number {
  const near = VIDEO_RATES.reduce((a, b) => (Math.abs(b - fps) < Math.abs(a - fps) ? b : a))
  return Math.abs(near - fps) / near < 0.015 ? Math.round(near * 1000) / 1000 : 0
}

export function useScreenHz(active: boolean): number {
  const [hz, setHz] = useState(0)
  useEffect(() => {
    if (!active) return
    let raf = 0
    let last = 0
    const gaps: number[] = []
    const tick = (now: number) => {
      if (last) gaps.push(now - last)
      last = now
      if (gaps.length < 90) {
        raf = requestAnimationFrame(tick)
        return
      }
      const median = gaps.toSorted((a, b) => a - b)[gaps.length >> 1]
      setHz(nearestRate(1000 / median))
    }
    raf = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(raf)
  }, [active])
  return hz
}

export function formatFps(fps: number): string {
  return Number.isInteger(fps) ? String(fps) : fps.toFixed(3).replace(/\.?0+$/, '')
}
