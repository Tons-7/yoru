import type { KeyboardEvent } from 'react'

export function arrowFocus(e: KeyboardEvent<HTMLElement>) {
  const choices = [...e.currentTarget.querySelectorAll<HTMLElement>('[role="radio"]')]
  const at = choices.indexOf(e.target as HTMLElement)
  if (at < 0) return
  const next =
    e.key === 'ArrowRight' || e.key === 'ArrowDown'
      ? (at + 1) % choices.length
      : e.key === 'ArrowLeft' || e.key === 'ArrowUp'
        ? (at - 1 + choices.length) % choices.length
        : -1
  if (next < 0) return
  e.preventDefault()
  choices[next].focus()
}
