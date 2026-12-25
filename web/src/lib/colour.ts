export type RGB = [number, number, number]
export type HSV = [number, number, number]

export function parseHex(v: string): string | null {
  const s = v.trim().replace(/^#/, '').toLowerCase()
  if (/^[0-9a-f]{3}$/.test(s)) return `#${[...s].map((c) => c + c).join('')}`
  return /^[0-9a-f]{6}$/.test(s) ? `#${s}` : null
}

export const toRgb = (hex: string): RGB => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16)) as RGB

export const toHex = (rgb: RGB) =>
  `#${rgb.map((v) => Math.round(Math.min(255, Math.max(0, v))).toString(16).padStart(2, '0')).join('')}`

export function toHsv(rgb: RGB): HSV {
  const [r, g, b] = rgb.map((v) => v / 255)
  const max = Math.max(r, g, b)
  const d = max - Math.min(r, g, b)
  let h = 0
  if (d) h = max === r ? ((g - b) / d) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4
  return [(h * 60 + 360) % 360, max ? d / max : 0, max]
}

export function fromHsv([h, s, v]: HSV): RGB {
  const f = (n: number) => {
    const k = (n + h / 60) % 6
    return (v - v * s * Math.max(0, Math.min(k, 4 - k, 1))) * 255
  }
  return [f(5), f(3), f(1)]
}

const linear = (c: number) => ((c /= 255) <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
const gamma = (c: number) => 255 * (c <= 0.0031308 ? 12.92 * c : 1.055 * Math.sign(c) * Math.abs(c) ** (1 / 2.4) - 0.055)

export const luminance = (rgb: RGB) => {
  const [r, g, b] = rgb.map(linear)
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

export const contrast = (a: RGB, b: RGB) => {
  const [x, y] = [luminance(a), luminance(b)].toSorted((m, n) => n - m)
  return (x + 0.05) / (y + 0.05)
}

function toOklch(rgb: RGB): [number, number, number] {
  const [r, g, b] = rgb.map(linear)
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b)
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b)
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b)
  const L = 0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s
  const A = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s
  const B = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s
  return [L, Math.hypot(A, B), (Math.atan2(B, A) * 180) / Math.PI]
}

function fromOklch(L: number, C: number, H: number): RGB {
  const at = (c: number): RGB => {
    const A = c * Math.cos((H * Math.PI) / 180)
    const B = c * Math.sin((H * Math.PI) / 180)
    const l = (L + 0.3963377774 * A + 0.2158037573 * B) ** 3
    const m = (L - 0.1055613458 * A - 0.0638541728 * B) ** 3
    const s = (L - 0.0894841775 * A - 1.291485548 * B) ** 3
    return [
      gamma(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
      gamma(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
      gamma(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
    ]
  }
  const fits = (rgb: RGB) => rgb.every((v) => v >= -0.5 && v <= 255.5)
  if (fits(at(C))) return at(C)
  let lo = 0
  let hi = C
  for (let i = 0; i < 20; i++) {
    const mid = (lo + hi) / 2
    if (fits(at(mid))) lo = mid
    else hi = mid
  }
  return at(lo)
}

const BASE: Record<string, string> = {
  '950': '#0b0c10',
  '900': '#15171d',
  '850': '#1a1c23',
  '800': '#1e212a',
  '750': '#282c37',
  '700': '#323745',
}

const WHITE: RGB = [255, 255, 255]
const BLACK: RGB = [0, 0, 0]

const warmth = (h: number) => {
  const d = Math.abs(((((h - 60) % 360) + 540) % 360) - 180)
  return d <= 60 ? 0.35 : d >= 90 ? 1 : 0.35 + (0.65 * (d - 60)) / 30
}

export function customPalette(hex: string): Record<string, string> {
  const picked = toRgb(hex)
  const [l, C, H] = toOklch(picked)
  const tint = Math.min(0.018, C * 0.12) * warmth(H)
  const vars: Record<string, string> = {}
  for (const [k, v] of Object.entries(BASE)) vars[`--color-base-${k}`] = toHex(fromOklch(toOklch(toRgb(v))[0], tint, H))
  const page = toRgb(vars['--color-base-950'])
  let L = l
  let rgb = picked
  while (contrast(rgb, page) < 3 && L < 0.97) {
    L += 0.01
    rgb = fromOklch(L, C, H)
  }
  const shade = (x: number, c: number) => toHex(fromOklch(Math.min(x, 0.99), c, H))
  const on = contrast(rgb, WHITE) >= contrast(rgb, BLACK) ? WHITE : BLACK
  let hover = shade(L - 0.07, C)
  if (contrast(toRgb(hover), on) < 4.5) hover = shade(L + 0.06, C)
  return {
    ...vars,
    '--color-accent-100': shade(Math.max(0.94, L + 0.1), C * 0.25),
    '--color-accent-200': shade(Math.max(0.86, L + 0.06), C * 0.5),
    '--color-accent-300': shade(Math.max(0.77, L + 0.04), C * 0.8),
    '--color-accent-400': shade(Math.max(0.68, L + 0.02), C * 0.95),
    '--color-accent-500': rgb === picked ? hex : toHex(rgb),
    '--color-accent-600': hover,
    '--color-on-accent': toHex(on),
  }
}
