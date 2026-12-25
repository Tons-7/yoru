import { airplayHere } from './airplay'

const VIDEO: [token: string, codec: string][] = [
  ['hevc', 'hvc1.1.6.L120.90'],
  ['hevc-10', 'hvc1.2.4.L120.90'],
  ['h264-10', 'avc1.6e0028'],
  ['h264-444', 'avc1.f40028'],
  ['av1', 'av01.0.08M.08'],
  ['av1-10', 'av01.0.08M.10'],
  ['vp9', 'vp09.00.40.08'],
  ['vp9-10', 'vp09.02.40.10'],
]
const AUDIO: [token: string, codec: string][] = [
  ['flac', 'flac'],
  ['opus', 'opus'],
  ['ac3', 'ac-3'],
  ['eac3', 'ec-3'],
]

type MediaSourceLike = { isTypeSupported(type: string): boolean }

function mediaSource(): MediaSourceLike | undefined {
  const w = window as unknown as { ManagedMediaSource?: MediaSourceLike; MediaSource?: MediaSourceLike }
  return w.ManagedMediaSource ?? w.MediaSource
}

const inHardware = (token: string) => token === 'hevc' || (token === 'av1' && !airplayHere())

async function decodes(kind: 'video' | 'audio', codec: string): Promise<'no' | 'yes' | 'hardware'> {
  const contentType = `${kind}/mp4; codecs="${codec}"`
  const source = mediaSource()
  const plays = source ? source.isTypeSupported(contentType) : document.createElement('video').canPlayType(contentType) === 'probably'
  if (!plays) return 'no'
  if (!navigator.mediaCapabilities?.decodingInfo) return 'yes'
  const info = await navigator.mediaCapabilities
    .decodingInfo({
      type: source ? 'media-source' : 'file',
      ...(kind === 'video'
        ? { video: { contentType, width: 1920, height: 1080, bitrate: 8_000_000, framerate: 24 } }
        : { audio: { contentType, channels: '6', bitrate: 640_000, samplerate: 48_000 } }),
    })
    .catch(() => null)
  if (!info) return 'yes'
  if (!info.supported || !info.smooth) return 'no'
  return info.powerEfficient ? 'hardware' : 'yes'
}

let codecs: Promise<string[]> | undefined

export async function deviceCaps(strict = false): Promise<string> {
  codecs ??= Promise.all([
    ...VIDEO.map(async ([token, codec]) => {
      const how = await decodes('video', codec)
      if (how === 'no') return []
      return how === 'hardware' && inHardware(token) ? [token, `${token}-hw`] : [token]
    }),
    ...AUDIO.map(async ([token, codec]) => ((await decodes('audio', codec)) === 'no' ? [] : [token])),
  ]).then((tokens) => tokens.flat())
  const list = strict ? [] : await codecs
  const hdr = matchMedia('(dynamic-range: high)').matches ? ['hdr'] : []
  return [...list, ...hdr, `ch${speakers()}`].join(',')
}

function speakers(): number {
  try {
    const context = new AudioContext()
    const n = context.destination.maxChannelCount
    void context.close()
    return n
  } catch {
    return 0
  }
}
