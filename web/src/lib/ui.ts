import { createContext, type KeyboardEvent } from 'react'
import { cx } from './format'

export type ButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger'
export type ButtonSize = 'sm' | 'md' | 'lg'

const VARIANTS: Record<ButtonVariant, string> = {
  primary: 'bg-accent-500 text-on-accent hover:bg-accent-600',
  secondary: 'bg-base-800 text-base-100 hover:bg-base-750',
  ghost: 'text-base-300 hover:bg-base-800 hover:text-white',
  danger: 'bg-red-600 text-white hover:bg-red-700',
}

const SIZES: Record<ButtonSize, string> = {
  sm: 'h-8 rounded-lg px-3 text-xs',
  md: 'h-10 rounded-xl px-4 text-sm',
  lg: 'h-11 rounded-xl px-5 text-[15px] pointer-coarse:min-h-12',
}

export const overlayButton = 'rounded-md px-3 py-1.5 text-sm pointer-coarse:min-h-11'

export const confirmPanel =
  'relative w-full max-w-sm animate-rise rounded-xl border border-base-800 bg-base-900 p-5 shadow-2xl'

export const confirmTitle = 'text-lg font-semibold text-white'

export const focusRing =
  'focus:outline-hidden focus-visible:ring-2 focus-visible:ring-white focus-visible:ring-offset-2 focus-visible:ring-offset-base-950'

export function buttonClass(variant: ButtonVariant = 'secondary', size: ButtonSize = 'md') {
  return cx(
    'press inline-flex shrink-0 items-center justify-center gap-1.5 font-medium whitespace-nowrap transition-[background-color,color,transform] disabled:pointer-events-none disabled:opacity-50 pointer-coarse:min-h-11',
    focusRing,
    VARIANTS[variant],
    SIZES[size],
  )
}

export function saveOnEnter(e: KeyboardEvent<HTMLInputElement>) {
  if (e.key !== 'Enter') return
  const box = e.currentTarget
  box.blur()
  if (!window.matchMedia('(pointer: coarse)').matches) box.focus()
}

export const ControlLabel = createContext<string | undefined>(undefined)
export const ControlHint = createContext<string | undefined>(undefined)
