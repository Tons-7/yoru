import { useEffect, useRef } from 'react'

export interface Cue {
  start: number
  end: number
  text: string
  top?: boolean
}

const time = (t: string) => {
  const [h, m, s] = t.trim().split(':')
  return Number(h) * 3600 + Number(m) * 60 + Number(s)
}

function atTop(text: string): boolean {
  const [, kind, place] = /\{[^}]*?\\(an?)(\d+)/.exec(text) ?? []
  const n = Number(place)
  return kind === 'an' ? n >= 7 && n <= 9 : n >= 5 && n <= 7
}

function assCues(ass: string): Cue[] {
  const spoken: Cue[] = []
  const signs: Cue[] = []
  const seen = new Set<string>()
  let format: string[] = []
  let events = false
  for (const raw of ass.split(/\r?\n/)) {
    const line = raw.trim()
    if (line.startsWith('[')) {
      events = line.toLowerCase() === '[events]'
      continue
    }
    if (!events) continue
    if (line.startsWith('Format:')) {
      format = line.slice(7).split(',').map((f) => f.trim().toLowerCase())
      continue
    }
    if (!line.startsWith('Dialogue:') || format.length === 0) continue
    const fields = line.slice(9).split(',')
    const text = fields.slice(format.length - 1).join(',')
    const at = (name: string) => fields[format.indexOf(name)] ?? ''
    if (/\\p[1-9]/.test(text)) continue
    const plain = text
      .replace(/\{[^}]*\}/g, '')
      .replace(/\\[Nn]/g, '\n')
      .replace(/\\h/g, ' ')
      .trim()
    if (!plain) continue
    const cue = { start: time(at('start')), end: time(at('end')), text: plain, top: atTop(text) }
    const placed = /\\(pos|move)\(/.test(text)
    const key = `${placed}|${cue.start}|${cue.end}|${cue.text}`
    if (seen.has(key)) continue
    seen.add(key)
    ;(placed ? signs : spoken).push(cue)
  }
  return spoken.length ? spoken : uncrowded(signs)
}

const CROWD = 4

function uncrowded(signs: Cue[]): Cue[] {
  const crowded = new Set<Cue>()
  let on: Cue[] = []
  for (const cue of signs.toSorted((a, b) => a.start - b.start)) {
    on = [...on.filter((c) => c.end > cue.start), cue]
    if (on.length > CROWD) on.forEach((c) => crowded.add(c))
  }
  return signs.filter((c) => !crowded.has(c))
}

export function useNativeCaptions(
  video: HTMLVideoElement | null,
  source: { url: string; whole?: boolean } | undefined,
  showing: boolean,
  delay: number,
) {
  const track = useRef<{ video: HTMLVideoElement; tt: TextTrack } | null>(null)
  const cues = useRef<Cue[]>([])
  const loaded = useRef<string | undefined>(undefined)
  const shift = useRef(delay)
  const url = source?.url
  const whole = !!source?.whole

  useEffect(() => {
    if (!video || !url || !showing) return
    if (track.current?.video !== video) track.current = { video, tt: video.addTextTrack('subtitles', 'Subtitles') }
    const tt = track.current.tt
    if (loaded.current !== url) {
      loaded.current = url
      cues.current = []
      place(tt, [], 0)
    }
    let stop = false
    let timer: number | undefined
    let filling = false
    let sought = false
    let done = false
    const fill = async () => {
      window.clearTimeout(timer)
      video.removeEventListener('play', fill)
      filling = true
      sought = false
      try {
        const res = await fetch(whole ? url : `${url}?at=${Math.floor(video.currentTime)}`)
        if (stop) return
        if (!res.ok) throw new Error(`HTTP ${res.status}`)
        const body = await res.text()
        if (stop) return
        cues.current = assCues(body)
        place(tt, cues.current, shift.current)
        done = whole || res.headers.get('X-Yoru-Complete') === 'true'
      } catch {}
      filling = false
      if (!stop && !done) timer = window.setTimeout(sought ? fill : again, sought ? 0 : 10_000)
    }
    const again = () => {
      if (video.paused) video.addEventListener('play', fill, { once: true })
      else void fill()
    }
    const onSeeked = () => {
      if (done || whole) return
      if (filling) sought = true
      else void fill()
    }
    void fill()
    video.addEventListener('seeked', onSeeked)
    tt.mode = 'showing'
    return () => {
      stop = true
      window.clearTimeout(timer)
      video.removeEventListener('play', fill)
      video.removeEventListener('seeked', onSeeked)
      tt.mode = 'hidden'
    }
  }, [video, url, whole, showing])

  useEffect(() => {
    shift.current = delay
    if (track.current && showing) place(track.current.tt, cues.current, delay)
  }, [delay, showing])
}

const MARKUP: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;' }
const placed = new WeakMap<TextTrack, VTTCue[]>()

function place(tt: TextTrack, lines: Cue[], delay: number) {
  for (const old of placed.get(tt) ?? []) tt.removeCue(old)
  const now: VTTCue[] = []
  for (const c of lines) {
    if (c.end + delay <= 0) continue
    const cue = new VTTCue(Math.max(0, c.start + delay), c.end + delay, c.text.replace(/[&<>]/g, (m) => MARKUP[m]))
    if (c.top) cue.line = 0
    tt.addCue(cue)
    now.push(cue)
  }
  placed.set(tt, now)
}
