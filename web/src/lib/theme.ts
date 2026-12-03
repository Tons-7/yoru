import { useEffect } from 'react'
import { customPalette, parseHex } from './colour'
import { usePrefs } from './queries'

export const THEMES = [
  { id: 'blurple', name: 'Blurple', accent: '#5865f2' },
  { id: 'violet', name: 'Violet', accent: '#6a55f5' },
  { id: 'moon', name: 'Moon', accent: '#2c6fdc' },
  { id: 'sakura', name: 'Sakura', accent: '#d13a72' },
  { id: 'tide', name: 'Tide', accent: '#0d7c83' },
  { id: 'mono', name: 'Black and white', accent: '#ffffff' },
] as const
export type Theme = (typeof THEMES)[number]['id'] | 'custom'

const KEY = 'yoru.theme'
const STYLE = 'yoru-custom-theme'

export const asTheme = (v: unknown): Theme => (v === 'custom' ? 'custom' : (THEMES.find((t) => t.id === v)?.id ?? 'blurple'))

function paintCustom(accent: string | null) {
  let el = document.getElementById(STYLE)
  if (!accent) {
    el?.remove()
    return
  }
  if (!el) {
    el = document.createElement('style')
    el.id = STYLE
    document.head.append(el)
  }
  const { '--color-base-950': page, ...vars } = customPalette(accent)
  const decl = Object.entries(vars).map(([k, v]) => `${k}:${v};`).join('')
  el.textContent = `:root[data-theme='custom']{${decl}}:root[data-theme='custom']:not([data-black]){--color-base-950:${page}}`
}

function paint(theme: Theme, black: boolean, accent: string | null) {
  const root = document.documentElement
  const custom = theme === 'custom' && accent ? accent : null
  paintCustom(custom)
  root.dataset.theme = theme === 'custom' && !custom ? 'blurple' : theme
  root.toggleAttribute('data-black', black)
  const style = getComputedStyle(root)
  const page = style.getPropertyValue('--color-base-950').trim()
  if (page) document.querySelector('meta[name="theme-color"]')?.setAttribute('content', page)
  return { page, on: style.getPropertyValue('--color-on-accent').trim(), fill: style.getPropertyValue('--color-accent-500').trim() }
}

export function previewAccent(accent: string) {
  paint('custom', document.documentElement.hasAttribute('data-black'), accent)
}

export function restoreTheme() {
  try {
    const kept = JSON.parse(localStorage.getItem(KEY) ?? '{}') as { theme?: unknown; black?: unknown; accent?: unknown }
    paint(asTheme(kept.theme), kept.black === true, typeof kept.accent === 'string' ? parseHex(kept.accent) : null)
  } catch {
    paint('blurple', false, null)
  }
}

export function useTheme() {
  const prefs = usePrefs().data?.effective
  const theme = prefs && asTheme(prefs['display.theme'])
  const black = prefs?.['display.black'] === 'true'
  const accent = parseHex(prefs?.['display.accent'] ?? '')
  useEffect(() => {
    if (!theme) return
    const { page, on, fill } = paint(theme, black, accent)
    try {
      localStorage.setItem(KEY, JSON.stringify(theme === 'custom' ? { theme, black, accent, fill, page, on } : { theme, black }))
    } catch {
      return
    }
  }, [theme, black, accent])
}
