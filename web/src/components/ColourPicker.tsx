import { useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react'
import { fromHsv, parseHex, toHex, toHsv, toRgb, type HSV } from '../lib/colour'
import { cx } from '../lib/format'
import { saveOnEnter } from '../lib/ui'
import { inputClass } from './ui'

const SWATCHES = [
  ['Ruby', '#e54666'],
  ['Crimson', '#e93d82'],
  ['Pink', '#d6409f'],
  ['Plum', '#ab4aba'],
  ['Purple', '#8e4ec6'],
  ['Indigo', '#3e63dd'],
  ['Blue', '#0090ff'],
  ['Sky', '#7ce2fe'],
  ['Cyan', '#00a2c7'],
  ['Teal', '#12a594'],
  ['Mint', '#86ead4'],
  ['Orange', '#f76b15'],
] as const

const HUES = ['Red', 'Orange', 'Yellow', 'Lime', 'Green', 'Mint', 'Cyan', 'Sky', 'Blue', 'Purple', 'Magenta', 'Pink']

const clamp = (v: number) => Math.min(1, Math.max(0, v))

function drag(move: (x: number, y: number, final: boolean) => void, end: () => void) {
  const at = (e: PointerEvent<HTMLElement>, final: boolean) => {
    const r = e.currentTarget.getBoundingClientRect()
    move(clamp((e.clientX - r.left) / r.width), clamp((e.clientY - r.top) / r.height), final)
  }
  const held = (e: PointerEvent<HTMLElement>) => e.currentTarget.hasPointerCapture(e.pointerId)
  return {
    onPointerDown: (e: PointerEvent<HTMLElement>) => {
      if (e.button !== 0) return
      e.currentTarget.setPointerCapture(e.pointerId)
      e.currentTarget.focus()
      at(e, false)
    },
    onPointerMove: (e: PointerEvent<HTMLElement>) => {
      if (held(e)) at(e, false)
    },
    onPointerUp: (e: PointerEvent<HTMLElement>) => {
      if (held(e)) at(e, true)
    },
    onPointerCancel: (e: PointerEvent<HTMLElement>) => {
      if (held(e)) end()
    },
  }
}

function arrows(e: KeyboardEvent, step: (dx: number, dy: number) => void) {
  const by = e.shiftKey ? 0.1 : 0.01
  const d = { ArrowLeft: [-by, 0], ArrowRight: [by, 0], ArrowUp: [0, by], ArrowDown: [0, -by] }[e.key]
  if (!d) return
  e.preventDefault()
  step(d[0], d[1])
}

export function ColourPicker({
  value,
  onChange,
  action,
}: {
  value: string
  onChange: (hex: string, final: boolean) => void
  action?: ReactNode
}) {
  const [hsv, setHsv] = useState<HSV>(() => toHsv(toRgb(value)))
  const [seen, setSeen] = useState(value)
  const hex = toHex(fromHsv(hsv))
  if (value !== seen) {
    setSeen(value)
    if (value !== hex) setHsv(toHsv(toRgb(value)))
  }
  const [h, s, v] = hsv

  const set = (next: HSV, final: boolean) => {
    setHsv(next)
    const out = toHex(fromHsv(next))
    setSeen(out)
    onChange(out, final)
  }
  const setHex = (out: string, final: boolean) => {
    const next = toHsv(toRgb(out))
    if (next[1] === 0 || next[2] === 0) next[0] = h
    setHsv(next)
    setSeen(out)
    onChange(out, final)
  }
  const done = () => onChange(hex, true)

  return (
    <div className="grid gap-3">
      <div role="group" aria-label="Ready-made colours" className="grid grid-cols-6 justify-items-center">
        {SWATCHES.map(([name, c]) => (
          <button
            key={c}
            type="button"
            aria-label={name}
            aria-pressed={value.toLowerCase() === c}
            onClick={() => setHex(c, true)}
            className="grid size-11 place-items-center rounded-full outline-hidden focus-visible:ring-2 focus-visible:ring-white"
          >
            <span
              aria-hidden
              className={cx(
                'size-8 rounded-full shadow-[inset_0_0_0_1px_rgb(255_255_255/0.12)]',
                value.toLowerCase() === c && 'ring-2 ring-white ring-offset-2 ring-offset-base-750',
              )}
              style={{ background: c }}
            />
          </button>
        ))}
      </div>
      <div
        role="slider"
        tabIndex={0}
        aria-label="Shade"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(v * 100)}
        aria-valuetext={`${Math.round(s * 100)}% colour, ${Math.round(v * 100)}% brightness`}
        {...drag((x, y, final) => set([h, x, 1 - y], final), done)}
        onKeyDown={(e) => arrows(e, (dx, dy) => set([h, clamp(s + dx), clamp(v + dy)], false))}
        className="relative h-40 w-full cursor-crosshair touch-none rounded-xl outline-hidden focus-visible:ring-2 focus-visible:ring-white"
        style={{ background: `linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, hsl(${h} 100% 50%))` }}
      >
        <span
          aria-hidden
          className="pointer-events-none absolute size-5 -translate-1/2 rounded-full border-2 border-white shadow-[0_0_0_1px_rgb(0_0_0/0.5)]"
          style={{ left: `${s * 100}%`, top: `${(1 - v) * 100}%`, background: hex }}
        />
      </div>
      <div
        role="slider"
        tabIndex={0}
        aria-label="Hue"
        aria-valuemin={0}
        aria-valuemax={360}
        aria-valuenow={Math.round(h)}
        aria-valuetext={`${HUES[Math.round(h / 30) % 12]}, ${Math.round(h)} degrees`}
        {...drag((x, _y, final) => set([Math.min(x * 360, 359.9), s, v], final), done)}
        onKeyDown={(e) => arrows(e, (dx, dy) => set([(h + (dx + dy) * 360 + 360) % 360, s, v], false))}
        className="group relative flex h-11 cursor-pointer touch-none items-center rounded-full outline-hidden"
      >
        <div
          className="h-3 w-full rounded-full"
          style={{ background: 'linear-gradient(to right, #f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00)' }}
        />
        <span
          aria-hidden
          className="pointer-events-none absolute size-6 -translate-x-1/2 rounded-full border-2 border-white shadow-[0_0_0_1px_rgb(0_0_0/0.5)] group-focus-visible:ring-2 group-focus-visible:ring-white group-focus-visible:ring-offset-2 group-focus-visible:ring-offset-base-750"
          style={{ left: `${(h / 360) * 100}%`, background: `hsl(${h} 100% 50%)` }}
        />
      </div>
      <div className="sticky bottom-0 -mt-2 flex items-end gap-2 bg-base-750 pt-2">
        <span aria-hidden className="size-11 shrink-0 rounded-xl border border-white/10" style={{ background: hex }} />
        <HexField value={hex.toUpperCase()} onValue={setHex} />
        {action && <div className="ml-auto">{action}</div>}
      </div>
    </div>
  )
}

function HexField({ value, onValue }: { value: string; onValue: (hex: string, final: boolean) => void }) {
  const [text, setText] = useState<string | null>(null)
  const apply = (t: string, final: boolean) => {
    const out = final || t.replace(/[#\s]/g, '').length === 6 ? parseHex(t) : null
    if (out && (final || out !== parseHex(value))) onValue(out, final)
  }
  return (
    <label className="grid gap-1">
      <span className="text-xs text-base-400">Hex</span>
      <input
        value={text ?? value}
        autoComplete="off"
        spellCheck={false}
        maxLength={7}
        onChange={(e) => {
          setText(e.target.value)
          apply(e.target.value, false)
        }}
        onBlur={() => {
          if (text !== null) apply(text, true)
          setText(null)
        }}
        onKeyDown={saveOnEnter}
        className={`${inputClass} w-28 tabular-nums`}
      />
    </label>
  )
}
