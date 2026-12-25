import type JASSUB from 'jassub'

const FONT = 'Noto Sans JP'
const FONT_URL = '/api/fonts/japanese'
const KANA = /[\u3040-\u30ff]/

export function japaneseLines(language: string | undefined, ass: string): boolean {
  if (/^(ja|jp|jpn)\b/i.test(language ?? '')) return true
  const lines = ass.match(/^Dialogue:.*$/gm) ?? []
  return lines.length > 0 && lines.filter((line) => KANA.test(line)).length > lines.length / 2
}

export async function giveJapaneseFont(renderer: JASSUB): Promise<void> {
  const res = await fetch(FONT_URL).catch(() => null)
  if (!res?.ok) return
  const font = new Uint8Array(await res.arrayBuffer())
  await renderer.renderer.addFonts([font])
  await renderer.renderer.setDefaultFont(FONT)
}
