const HEAD = `[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080
WrapStyle: 0

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,64,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,3,1,2,80,80,54,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
`

const STAMP = /(?:(\d+):)?(\d{1,2}):(\d{2})[.,](\d{1,3})/

function seconds(stamp: string): number | null {
  const m = STAMP.exec(stamp)
  if (!m) return null
  return Number(m[1] ?? 0) * 3600 + Number(m[2]) * 60 + Number(m[3]) + Number(m[4].padEnd(3, '0')) / 1000
}

function assTime(t: number): string {
  const cs = Math.round(t * 100)
  const h = Math.floor(cs / 360000)
  const m = Math.floor((cs % 360000) / 6000)
  const s = Math.floor((cs % 6000) / 100)
  const pad = (n: number) => String(n).padStart(2, '0')
  return `${h}:${pad(m)}:${pad(s)}.${pad(cs % 100)}`
}

function assText(lines: string[]): string {
  let text = lines
    .join('\\N')
    .replace(/\{(\\[^}]*)\}|[{}]/g, (_, tags?: string) => {
      const kept = tags?.match(/\\an[1-9](?!\d)|\\[ibu][01](?!\d)/g)
      return kept ? `{${kept.join('')}}` : ''
    })
    .replace(/<\/?i>/g, (t) => (t[1] === '/' ? '{\\i0}' : '{\\i1}'))
    .replace(/<\/?b>/g, (t) => (t[1] === '/' ? '{\\b0}' : '{\\b1}'))
  for (let was = ''; was !== text; ) {
    was = text
    text = text.replace(/<[^>]*>/g, '')
  }
  return text.replace(/&(amp|lt|gt|quot|apos|nbsp|#\d+|#x[0-9a-f]+);/gi, (_, name: string) => {
    const lower = name.toLowerCase()
    if (lower.startsWith('#x')) return String.fromCodePoint(parseInt(lower.slice(2), 16))
    if (lower.startsWith('#')) return String.fromCodePoint(parseInt(lower.slice(1), 10))
    return { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' }[lower] ?? ''
  })
}

function textToASS(text: string): string {
  const events: string[] = []
  for (const block of text.replace(/\r/g, '').split(/\n{2,}|\n(?:[ \t]*\n)+(?=(?:[^\n]*\n)?[^\n]*-->)/)) {
    const lines = block.split('\n')
    const at = lines.findIndex((l) => l.includes('-->'))
    if (at < 0) continue
    const [from, to] = lines[at].split('-->')
    const start = seconds(from)
    const end = seconds(to)
    const body = lines.slice(at + 1).filter((l) => l.trim())
    if (start === null || end === null || body.length === 0) continue
    events.push(`Dialogue: 0,${assTime(start)},${assTime(end)},Default,,0,0,0,,${assText(body)}`)
  }
  return HEAD + events.join('\n') + '\n'
}

function decoded(raw: ArrayBuffer): string {
  const [a, b] = new Uint8Array(raw)
  if (a === 0xff && b === 0xfe) return new TextDecoder('utf-16le').decode(raw)
  if (a === 0xfe && b === 0xff) return new TextDecoder('utf-16be').decode(raw)
  for (const encoding of ['utf-8', 'shift_jis', 'euc-jp']) {
    try {
      const text = new TextDecoder(encoding, { fatal: true }).decode(raw)
      if (encoding === 'utf-8' || /[\u3041-\u30fa]/.test(text)) return text
    } catch {}
  }
  return new TextDecoder('windows-1252').decode(raw)
}

export async function readSubtitleFile(file: File): Promise<string> {
  const text = decoded(await file.arrayBuffer())
  if (/^\s*\[Script Info\]/i.test(text)) return text
  const ass = textToASS(text)
  if (!/^Dialogue:/m.test(ass)) throw new Error(`No subtitle lines in ${file.name}; Yoru reads .ass, .ssa, .srt and .vtt`)
  return ass
}
