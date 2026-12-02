import { useEffect } from 'react'
import { usePrefs } from './queries'

export const THEMES = [
  { id: 'blurple', name: 'Blurple', accent: '#5865f2' },
  { id: 'violet', name: 'Violet', accent: '#6a55f5' },
  { id: 'moon', name: 'Moon', accent: '#2c6fdc' },
  { id: 'sakura', name: 'Sakura', accent: '#d13a72' },
  { id: 'tide', name: 'Tide', accent: '#0d7c83' },
  { id: 'mono', name: 'Black and white', accent: '#ffffff' },
] as const
export type Theme = (typeof THEMES)[number]['id']

const KEY = 'yoru.theme'

export const asTheme = (v: unknown): Theme => THEMES.find((t) => t.id === v)?.id ?? 'blurple'

function paint(theme: Theme, black: boolean) {
  const root = document.documentElement
  root.dataset.theme = theme
  root.toggleAttribute('data-black', black)
  const page = getComputedStyle(root).getPropertyValue('--color-base-950').trim()
  if (page) document.querySelector('meta[name="theme-color"]')?.setAttribute('content', page)
}

export function restoreTheme() {
  try {
    const kept = JSON.parse(localStorage.getItem(KEY) ?? '{}') as { theme?: unknown; black?: unknown }
    paint(asTheme(kept.theme), kept.black === true)
  } catch {
    paint('blurple', false)
  }
}

export function useTheme() {
  const prefs = usePrefs().data?.effective
  const theme = prefs && asTheme(prefs['display.theme'])
  const black = prefs?.['display.black'] === 'true'
  useEffect(() => {
    if (!theme) return
    paint(theme, black)
    try {
      localStorage.setItem(KEY, JSON.stringify({ theme, black }))
    } catch {
      return
    }
  }, [theme, black])
}
