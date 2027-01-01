import { useCallback, useEffect, useEffectEvent, useRef, useState, type RefObject } from 'react'
import type Hls from 'hls.js'
import type { Fragment } from 'hls.js'
import type JASSUB from 'jassub'
import jassubWorkerUrl from './subtitle-worker?worker&url'
import jassubWasmUrl from 'jassub/dist/wasm/jassub-worker.wasm?url'
import jassubModernWasmUrl from 'jassub/dist/wasm/jassub-worker-modern.wasm?url'
import type { PgsRenderer } from 'libpgs'
import pgsWorkerUrl from 'libpgs/dist/libpgs.worker.js?url'
import { api, type SkipRange, type StreamInfo, type SubtitleTrack } from '../lib/api'
import { restyle as restyleASS, type SubLook } from './subLook'
import { giveJapaneseFont, japaneseLines } from './japanese'
import { airplayHere } from './airplay'
import { setFloating } from '../lib/miniplayer'
import { reach } from '../lib/reach'
import { jump } from '../lib/seekIntent'

export function warmPlayer() {
  void import('hls.js').catch(() => {})
  void import('jassub').catch(() => {})
}

interface Incoming {
  now?: Fragment
  last?: Fragment
}

function pieceTimes(piece?: Fragment): { pc: number; link: number } {
  const { start = 0, first = 0, end = 0 } = piece?.stats.loading ?? {}
  return first ? { pc: first - start, link: (end || performance.now()) - first } : { pc: 0, link: 0 }
}

function noteSubtitles(streamId: string, detail: Record<string, unknown>) {
  const [animeId, episode] = streamId.split('-').map(Number)
  if (!animeId || !episode) return
  void api.post('/api/playback/note', { animeId, episode, event: 'subtitles', detail }).catch(() => {})
}

const REFUSED_CODEC = new Set<string>(['bufferAddCodecError', 'bufferIncompatibleCodecsError', 'manifestIncompatibleCodecsError'])

export function useHlsSource(
  video: HTMLVideoElement | null,
  playlist?: string,
  startAt = 0,
  onGone?: () => void,
  onUndecodable?: () => boolean,
  airplay?: string,
  onReopen?: () => void,
) {
  const [failure, setFailure] = useState<{
    video: HTMLVideoElement
    playlist: string
    message: string
    final?: boolean
  } | null>(null)
  const current = failure && failure.video === video && failure.playlist === playlist ? failure : null
  const error = current?.message ?? null
  const hls = useRef<Hls | null>(null)
  const streamEnded = useRef(false)
  const incoming = useRef<Incoming>({})
  const readStart = useEffectEvent(() => startAt)
  const gone = useEffectEvent(() => onGone?.())
  const undecodable = useEffectEvent(() => !!onUndecodable?.())
  const readAirplay = useEffectEvent(() => airplay)
  const reopen = useEffectEvent(() => onReopen?.())
  const alternative = useRef<HTMLSourceElement | null>(null)
  useEffect(() => {
    if (alternative.current && airplay) alternative.current.src = airplay
  }, [airplay])

  useEffect(() => {
    if (!video || !playlist) return
    const setError = (message: string, final = false) => setFailure({ video, playlist, message, final })

    let cancelled = false
    let native = false
    streamEnded.current = false
    let seek: (() => void) | undefined
    let stopWaiting: (() => void) | undefined
    let recoveries = 0
    let recoveredAt = 0
    let unread = 0
    let reread: (() => void) | undefined
    const unloaded = () => {
      setError("The episode's stream could not be loaded.")
      stopWaiting ??= reach.subscribe(() => {
        if (!reach.gone()) reopen()
      })
      void reach.check()
    }
    let reloaded = false
    const refused = async () => {
      const status = await fetch(playlist, { credentials: 'same-origin' }).then(
        (res) => res.status,
        () => 0,
      )
      if (cancelled) return
      if (status === 404) return gone()
      if (status !== 200) return unloaded()
      if (!reloaded) {
        reloaded = true
        video.load()
        return
      }
      if (!undecodable()) setError("This device can't decode this release.")
    }
    const onMediaError = () => {
      if (!native) return
      const code = video.error?.code
      if (code === MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED && video.readyState < HTMLMediaElement.HAVE_METADATA) return void refused()
      const decode = code === MediaError.MEDIA_ERR_DECODE || code === MediaError.MEDIA_ERR_SRC_NOT_SUPPORTED
      if (decode && undecodable()) return
      setError(decode ? "This device can't decode this release." : 'Playback failed')
    }
    video.addEventListener('error', onMediaError)
    const onSeeking = () => {
      streamEnded.current = false
      reread?.()
    }
    video.addEventListener('seeking', onSeeking)
    const onTheTV = () =>
      !!(video as HTMLVideoElement & { webkitCurrentPlaybackTargetIsWireless?: boolean }).webkitCurrentPlaybackTargetIsWireless
    const onWireless = () => {
      if (!native && !onTheTV() && alternative.current && video.currentSrc && !video.currentSrc.startsWith('blob:')) reopen()
    }
    video.addEventListener('webkitcurrentplaybacktargetiswirelesschanged', onWireless)

    void (async () => {
      const loaded = await import('hls.js').catch(() => null)
      if (cancelled) return
      if (!loaded) {
        setError('The player could not load. Reload the page.')
        return
      }
      const HlsCtor = loaded.default

      if (!HlsCtor.isSupported()) {
        if (!video.canPlayType('application/vnd.apple.mpegurl')) {
          setError('This browser cannot play HLS.')
          return
        }
        native = true
        video.setAttribute('src', playlist)
        const at = readStart()
        if (at > 0) {
          seek = () => {
            if (Math.abs(video.currentTime - at) > 2) video.currentTime = at
          }
          video.addEventListener('loadedmetadata', seek, { once: true })
        }
        return
      }

      const start = readStart()
      const instance = new HlsCtor({
        preferManagedMediaSource: airplayHere() && !!readAirplay(),
        startPosition: start > 0 ? start : -1,
        maxBufferLength: 20,
        maxMaxBufferLength: 60,
        lowLatencyMode: false,
        manifestLoadPolicy: {
          default: {
            maxTimeToFirstByteMs: Infinity,
            maxLoadTimeMs: 20_000,
            timeoutRetry: { maxNumRetry: 8, retryDelayMs: 800, maxRetryDelayMs: 0 },
            errorRetry: { maxNumRetry: 8, retryDelayMs: 800, maxRetryDelayMs: 8000 },
          },
        },
        playlistLoadPolicy: {
          default: {
            maxTimeToFirstByteMs: 10_000,
            maxLoadTimeMs: 20_000,
            timeoutRetry: { maxNumRetry: 8, retryDelayMs: 0, maxRetryDelayMs: 0 },
            errorRetry: { maxNumRetry: 8, retryDelayMs: 1000, maxRetryDelayMs: 8000 },
          },
        },
        fragLoadPolicy: {
          default: {
            maxTimeToFirstByteMs: 10_000,
            maxLoadTimeMs: 120_000,
            timeoutRetry: { maxNumRetry: 10, retryDelayMs: 0, maxRetryDelayMs: 0 },
            errorRetry: { maxNumRetry: 10, retryDelayMs: 1000, maxRetryDelayMs: 8000 },
          },
        },
      })

      instance.on(HlsCtor.Events.FRAG_LOADING, (_event, data) => {
        incoming.current.now = data.frag
      })
      instance.on(HlsCtor.Events.FRAG_LOADED, (_event, data) => {
        incoming.current = { last: data.frag }
      })

      let buffered = false
      instance.on(HlsCtor.Events.FRAG_BUFFERED, (_event, { frag }) => {
        buffered = true
        if (frag.sn === 'initSegment') return
        const held = video.buffered
        for (let i = 0; i < held.length; i++) {
          if (held.start(i) > frag.end || held.end(i) < frag.end + 1) continue
          instance.trigger(HlsCtor.Events.BUFFER_FLUSHING, { startOffset: frag.end, endOffset: Infinity, type: null })
          break
        }
      })
      instance.on(HlsCtor.Events.BUFFER_EOS, () => {
        streamEnded.current = true
      })
      instance.on(HlsCtor.Events.BUFFER_RESET, () => {
        streamEnded.current = false
      })
      instance.on(HlsCtor.Events.ERROR, (_event, data) => {
        if (data.response?.code === 409) {
          instance.stopLoad()
          reopen()
          return
        }
        if (data.response?.code === 422) {
          instance.stopLoad()
          setError("Yoru couldn't convert this release to play here. Try another release, or play it in another app with Open or save.", true)
          return
        }
        if (data.response?.code === 424) {
          instance.stopLoad()
          clearTimeout(unread)
          reread = () => {
            clearTimeout(unread)
            reread = undefined
            setFailure(null)
            instance.startLoad(-1)
          }
          if (video.readyState < HTMLMediaElement.HAVE_FUTURE_DATA) {
            setError("Yoru can't read this part of the file. The drive may be away, or the file isn't complete.")
          } else unread = window.setTimeout(reread, 5000)
          return
        }
        if (REFUSED_CODEC.has(data.details) && undecodable()) {
          instance.stopLoad()
          return
        }
        if (!data.fatal) return
        switch (data.type) {
          case HlsCtor.ErrorTypes.NETWORK_ERROR:
            if (data.response?.code === 404) {
              instance.stopLoad()
              gone()
            } else if (
              data.details === HlsCtor.ErrorDetails.MANIFEST_LOAD_ERROR ||
              data.details === HlsCtor.ErrorDetails.MANIFEST_LOAD_TIMEOUT ||
              data.details === HlsCtor.ErrorDetails.MANIFEST_PARSING_ERROR
            ) {
              instance.stopLoad()
              unloaded()
            } else {
              instance.startLoad(buffered ? -1 : video.currentTime || (start > 0 ? start : -1))
            }
            break
          case HlsCtor.ErrorTypes.MEDIA_ERROR: {
            const now = Date.now()
            recoveries = now - recoveredAt < 10_000 ? recoveries + 1 : 1
            recoveredAt = now
            if (recoveries > 2) {
              if (undecodable()) {
                instance.stopLoad()
                break
              }
              setError("This browser can't decode this release. Try another release, or play it in another app with Open or save.")
              break
            }
            if (recoveries === 2) instance.swapAudioCodec()
            instance.recoverMediaError()
            break
          }
          default:
            setError(
              /manifest|level/i.test(data.details ?? '')
                ? "The episode's stream could not be loaded."
                : 'Playback stopped unexpectedly.',
            )
        }
      })

      const offer = () => {
        const remote = readAirplay()
        if (!remote || !airplayHere() || cancelled) return
        video.removeAttribute('disableremoteplayback')
        const source = (alternative.current ??= video.ownerDocument.createElement('source'))
        source.onerror = () => {
          if (!cancelled && onTheTV()) setError("The TV couldn't play this episode.")
        }
        source.type = 'application/x-mpegURL'
        source.src = remote
        if (source.parentNode !== video) video.append(source)
      }
      instance.on(HlsCtor.Events.MEDIA_ATTACHED, offer)

      instance.loadSource(playlist)
      instance.attachMedia(video)
      hls.current = instance
      offer()
    })()

    return () => {
      cancelled = true
      stopWaiting?.()
      incoming.current = {}
      clearTimeout(unread)
      video.removeEventListener('error', onMediaError)
      video.removeEventListener('seeking', onSeeking)
      video.removeEventListener('webkitcurrentplaybacktargetiswirelesschanged', onWireless)
      hls.current?.destroy()
      hls.current = null
      alternative.current?.remove()
      alternative.current = null
      if (native && seek) video.removeEventListener('loadedmetadata', seek)
      video.removeAttribute('src')
      video.load()
      setFailure(null)
    }
  }, [video, playlist])

  return { error, final: !!current?.final, hls, streamEnded, incoming }
}

export function useSeekRecovery(video: HTMLVideoElement | null, hls: RefObject<Hls | null>) {
  useEffect(() => {
    if (!video) return
    const request = video.requestVideoFrameCallback?.bind(video)
    if (!request) return

    let frames = 0
    let painted = 0
    let videoHandle = 0
    let paintHandle = 0
    let watching = false
    let timer = 0
    let attempts = 0

    const watch = () => {
      if (watching) return
      watching = true
      videoHandle = request(function onVideoFrame() {
        frames++
        if (watching) videoHandle = request(onVideoFrame)
      })
      paintHandle = requestAnimationFrame(function onPaint() {
        painted++
        if (watching) paintHandle = requestAnimationFrame(onPaint)
      })
    }
    const unwatch = () => {
      watching = false
      window.clearInterval(timer)
      video.cancelVideoFrameCallback?.(videoHandle)
      cancelAnimationFrame(paintHandle)
    }

    let later = false
    const rest = () => {
      unwatch()
      later = true
    }

    const arm = () => {
      window.clearInterval(timer)
      if (video.paused) return rest()
      later = false
      watch()
      const framesAtSeek = frames
      const paintedAtSeek = painted
      const timeAtSeek = video.currentTime
      timer = window.setInterval(() => {
        if (frames > framesAtSeek) {
          attempts = 0
          unwatch()
          return
        }
        if (video.paused) return rest()
        if (video.seeking || video.readyState < 3) return
        if (video.ownerDocument.visibilityState !== 'visible') return
        if (painted - paintedAtSeek < 10) return
        if (video.currentTime - timeAtSeek < 3) return

        unwatch()
        attempts++
        if (attempts === 1) {
          video.currentTime += 0.01
        } else if (attempts === 2) {
          hls.current?.recoverMediaError()
        }
      }, 1000)
    }

    const onPlay = () => {
      if (later && !video.seeking) arm()
    }

    video.addEventListener('seeked', arm)
    video.addEventListener('play', onPlay)
    return () => {
      unwatch()
      video.removeEventListener('seeked', arm)
      video.removeEventListener('play', onPlay)
    }
  }, [video, hls])
}

const KEEPALIVE_EVERY = 45_000

export function useKeepAlive(
  video: HTMLVideoElement | null,
  playlist?: string,
  onLost?: () => void,
) {
  const lost = useEffectEvent(() => onLost?.())

  useEffect(() => {
    if (!video || !playlist) return
    let cancelled = false

    const ping = async () => {
      try {
        const res = await fetch(playlist, { credentials: 'same-origin' })
        if (!cancelled && res.status === 404) lost()
      } catch {}
    }
    const kick = () => void ping()

    const id = window.setInterval(() => {
      if (!video.paused && !video.ended) void ping()
    }, KEEPALIVE_EVERY)
    const onVisible = () => {
      if (document.visibilityState === 'visible' && !video.paused && !video.ended) void ping()
    }
    document.addEventListener('visibilitychange', onVisible)
    video.addEventListener('play', kick)

    return () => {
      cancelled = true
      window.clearInterval(id)
      document.removeEventListener('visibilitychange', onVisible)
      video.removeEventListener('play', kick)
    }
  }, [video, playlist])
}

const STALL_COUNTS = 2_000
const SLOW_STALLS = 2
const SLOW_WINDOW = 90_000
const LONG_PIECE = 20_000
const ARRIVED_LATELY = 5_000

function watchArrival(incoming: RefObject<Incoming>) {
  let bytes = 0
  let at = 0
  return () => {
    const got = incoming.current.now?.stats.loaded ?? 0
    if (got > bytes) at = Date.now()
    bytes = got
    return Date.now() - at < ARRIVED_LATELY
  }
}

export function useSlowLink(video: HTMLVideoElement | null, incoming: RefObject<Incoming>, onSlow?: () => void) {
  const slow = useEffectEvent(() => onSlow?.())
  const watching = !!onSlow
  useEffect(() => {
    if (!video || !watching) return
    let since = 0
    let stalls: number[] = []
    let seeking = false
    const waiting = () => {
      if (!seeking && video.currentTime > 10) since = Date.now()
    }
    const resumed = () => {
      const now = Date.now()
      const { pc, link } = pieceTimes(incoming.current.last)
      if (since && now - since >= STALL_COUNTS && link >= pc) {
        stalls = [...stalls.filter((at) => now - at < SLOW_WINDOW), now]
        if (stalls.length >= SLOW_STALLS) {
          stalls = []
          slow()
        }
      }
      since = 0
    }
    const seek = () => {
      seeking = true
      since = 0
    }
    const sought = () => {
      seeking = false
    }
    const emptied = () => {
      since = 0
      stalls = []
    }
    const arriving = watchArrival(incoming)
    let told: Fragment | undefined
    const id = window.setInterval(() => {
      const piece = incoming.current.now
      if (!arriving() || !piece || piece === told || pieceTimes(piece).link < LONG_PIECE) return
      if (video.ownerDocument.visibilityState !== 'visible' || video.readyState > HTMLMediaElement.HAVE_CURRENT_DATA) return
      if (video.ended || (video.paused && video.played.length > 0)) return
      told = piece
      emptied()
      slow()
    }, 1000)
    video.addEventListener('emptied', emptied)
    video.addEventListener('waiting', waiting)
    video.addEventListener('playing', resumed)
    video.addEventListener('seeking', seek)
    video.addEventListener('seeked', sought)
    return () => {
      window.clearInterval(id)
      video.removeEventListener('emptied', emptied)
      video.removeEventListener('waiting', waiting)
      video.removeEventListener('playing', resumed)
      video.removeEventListener('seeking', seek)
      video.removeEventListener('seeked', sought)
    }
  }, [video, watching, incoming])
}

const STEADY_PIECES = 5
const RATED_PIECES = 10
const WORTH_SECONDS = 120

export function useSteadyLink(
  video: HTMLVideoElement | null,
  incoming: RefObject<Incoming>,
  onSteady?: (bitsPerSecond: number, playedSeconds: number) => void,
) {
  const steady = useEffectEvent((rate: number, played: number) => onSteady?.(rate, played))
  const watching = !!onSteady
  useEffect(() => {
    if (!video || !watching) return
    let played = 0
    let pieces: { bits: number; ms: number }[] = []
    let counted: Fragment | undefined
    const restart = () => {
      played = 0
      pieces = []
    }
    const waiting = () => {
      if (!video.seeking) restart()
    }
    const id = window.setInterval(() => {
      const piece = incoming.current.last
      if (piece && piece !== counted) {
        counted = piece
        const { loading, loaded } = piece.stats
        pieces = [...pieces, { bits: loaded * 8, ms: Math.max(1, loading.end - loading.start) }].slice(-RATED_PIECES)
      }
      if (video.paused || video.ended || video.seeking || video.ownerDocument.visibilityState !== 'visible') return
      played++
      if (pieces.length < STEADY_PIECES || !(video.duration - video.currentTime > WORTH_SECONDS)) return
      const bits = pieces.reduce((sum, p) => sum + p.bits, 0)
      const ms = pieces.reduce((sum, p) => sum + p.ms, 0)
      steady((bits / ms) * 1000, played)
    }, 1000)
    video.addEventListener('waiting', waiting)
    video.addEventListener('emptied', restart)
    return () => {
      window.clearInterval(id)
      video.removeEventListener('waiting', waiting)
      video.removeEventListener('emptied', restart)
    }
  }, [video, watching, incoming])
}

const STUCK_SECONDS = 15
const STUCK_SEEKING_SECONDS = 45
const STUCK_REBUILDS = 2
const STUCK_APART_MS = 60_000
const STUCK_START_MS = 45_000
const NUDGE = 0.05
const RECOVERED_AFTER = 0.5

export function useStallWatchdog(
  video: HTMLVideoElement | null,
  hls: RefObject<Hls | null>,
  incoming: RefObject<Incoming>,
  streamId?: string,
  onStuck?: () => void,
) {
  const stuck = useEffectEvent(() => onStuck?.())
  useEffect(() => {
    if (!video || !streamId) return
    let at = -1
    let still = 0
    let rebuilds = 0
    let rebuiltAt = 0
    let asking = false
    let played = false
    const since = Date.now()
    const arriving = watchArrival(incoming)
    const id = window.setInterval(() => {
      const t = video.currentTime
      const loading = arriving() && video.readyState <= HTMLMediaElement.HAVE_CURRENT_DATA
      const unseen = video.ownerDocument.visibilityState !== 'visible' && (!played || airplayHere())
      if (unseen || video.paused || video.ended || Math.abs(t - at) > NUDGE * 2) {
        if (at >= 0 && t > at && !video.seeking) played = true
        at = t
        still = 0
        return
      }
      still++
      if (!played && Date.now() - since < STUCK_START_MS) return
      if (loading || still < (video.seeking ? STUCK_SEEKING_SECONDS : STUCK_SECONDS) || asking || rebuilds >= STUCK_REBUILDS || Date.now() - rebuiltAt < STUCK_APART_MS) return
      asking = true
      api
        .get<{ complete: boolean; ranges: Array<[number, number]> }>(`/api/stream/${streamId}/loaded`)
        .then((res) => {
          const here = res.complete || res.ranges.some(([from, to]) => from <= t + 0.5 && to >= t + 5)
          if (!here || video.currentTime !== t || video.paused) return
          rebuilds++
          rebuiltAt = Date.now()
          still = 0
          stuck()
        })
        .catch(() => {})
        .finally(() => {
          asking = false
        })
    }, 1000)
    return () => window.clearInterval(id)
  }, [video, streamId, incoming])

  useEffect(() => {
    if (!video) return

    let last = -1
    let stalledFor = 0
    let attempts = 0
    let triedAt = 0

    const id = window.setInterval(() => {
      const t = video.currentTime
      const unseen = video.ownerDocument.visibilityState !== 'visible' && (video.played.length === 0 || airplayHere())
      if (unseen || video.paused || video.ended || video.seeking || t !== last) {
        if (video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA && Math.abs(t - triedAt) > RECOVERED_AFTER) attempts = 0
        last = t
        stalledFor = 0
        return
      }
      stalledFor++

      let ahead = false
      for (let i = 0; i < video.buffered.length; i++) {
        if (video.buffered.start(i) <= t + 0.5 && video.buffered.end(i) > t + 1) ahead = true
      }
      if (!ahead || stalledFor < 4 || attempts >= 2) return

      stalledFor = 0
      attempts++
      triedAt = t
      if (attempts === 1) video.currentTime = t + NUDGE
      else hls.current?.recoverMediaError()
    }, 1000)

    return () => window.clearInterval(id)
  }, [video, hls])
}

export interface SubtitleLook {
  scale: number
  delay: number
  preset?: SubLook
  raised?: boolean
  lift?: number
}

type ASSStyle = Awaited<ReturnType<JASSUB['renderer']['getStyles']>>[number]

const TYPESET_STYLE = /sign|song|kara|(?:^|[^b])title|logo|note|insert|\b(op|ed)\b/i

const SUBTITLE_RETRIES = 2

function scriptHeight(text: string): number {
  const y = Number(/^\s*PlayResY\s*:\s*(\d+)/im.exec(text)?.[1])
  if (y > 0) return y
  const x = Number(/^\s*PlayResX\s*:\s*(\d+)/im.exec(text)?.[1])
  return x > 0 ? (x === 1280 ? 1024 : Math.round((x * 3) / 4)) : 288
}

export function useSubtitles(
  video: HTMLVideoElement | null,
  stream: StreamInfo | undefined,
  trackIndex: number | null,
  fonts: string[] | null = [],
  rebuild?: unknown,
  look: SubtitleLook = { scale: 1, delay: 0 },
  onProblem?: (message: string) => void,
): boolean {
  const instance = useRef<JASSUB | null>(null)
  const pictures = useRef<PgsRenderer | null>(null)
  const destroying = useRef<Promise<unknown> | undefined>(undefined)
  const lookRef = useRef(look)
  lookRef.current = look
  const restyle = useRef<(() => Promise<void>) | null>(null)
  const repaint = useRef<(() => void) | null>(null)

  const fontsRef = useRef<string[]>([])
  fontsRef.current = fonts ?? []
  const fontsKnown = useRef(false)
  fontsKnown.current = fonts !== null
  const fontKey = fonts?.join('|') ?? null
  const fontsIn = useRef(new Set<string>())
  const fontsLoading = useRef<Promise<unknown>>(Promise.resolve())
  const drawing = useRef('')
  const [readyFor, setReadyFor] = useState('')

  const catchUp = useEffectEvent(async () => {
    const r = instance.current
    const drawn = drawing.current
    if (!r || !drawn) return
    const fresh = fontsRef.current.filter((url) => !fontsIn.current.has(url))
    for (const url of fresh) fontsIn.current.add(url)
    if (fresh.length) fontsLoading.current = Promise.all([fontsLoading.current, r.renderer?.addFonts(fresh).catch(() => {})])
    await fontsLoading.current
    if (instance.current !== r) return
    if (fresh.length) repaint.current?.()
    if (fontsKnown.current) setReadyFor(drawn)
  })
  useEffect(() => {
    void catchUp().catch(() => {})
  }, [fontKey])

  const [surface, setSurface] = useState(0)
  useEffect(() => {
    if (!video) return
    const rebuild = () => setSurface((n) => n + 1)
    video.addEventListener('loadedmetadata', rebuild)
    video.addEventListener('resize', rebuild)
    return () => {
      video.removeEventListener('loadedmetadata', rebuild)
      video.removeEventListener('resize', rebuild)
    }
  }, [video])

  useEffect(() => {
    if (!video || !stream) return

    const track: SubtitleTrack | undefined =
      trackIndex === null ? undefined : stream.subtitles?.find((t) => t.index === trackIndex)

    let cancelled = false
    let detach: (() => void) | undefined

    void (async () => {
      await Promise.race([destroying.current?.catch(() => {}), new Promise((done) => setTimeout(done, 250))])
      if (cancelled || !track) return

      if (!video.videoWidth || !video.videoHeight) return
      const drawn = `${stream.id}|${track.index}`
      const settle = () => !cancelled && setReadyFor(drawn)

      const load = async (what: string): Promise<Response | null> => {
        let broken = 0
        let wait = 30_000
        for (let said = false; !cancelled; await new Promise((r) => setTimeout(r, wait))) {
          const res = await fetch(track.url).catch(() => null)
          if (cancelled || res?.ok) return res
          wait = !res && !said ? 5000 : 30_000
          if (!said) {
            const error = res ? ((await res.json().catch(() => null)) as { error?: string } | null)?.error : null
            onProblem?.(error ?? `Couldn't load ${what}`)
            said = true
            settle()
          }
          if (res && res.status !== 409 && (res.status < 500 || ++broken > SUBTITLE_RETRIES)) return null
          if (res?.status === 409) {
            const asked = Date.now()
            await untilWatching(video, () => cancelled)
            wait = Math.max(0, 30_000 - (Date.now() - asked))
          }
        }
        return null
      }

      if (track.pictures) {
        const res = await load('these picture subtitles')
        if (!res || cancelled) return settle()
        const { PgsRenderer } = await import('libpgs')
        const data = await res.arrayBuffer()
        if (cancelled) return
        const pgs = new PgsRenderer({ video, workerUrl: pgsWorkerUrl, timeOffset: -lookRef.current.delay })
        pictures.current = pgs
        video.parentElement?.lastElementChild?.classList.add('PGS')
        await pgs.loadFromBuffer(data).catch(() => onProblem?.("Couldn't read these picture subtitles"))
        if (!cancelled) {
          pgs.renderAtTimestamp(-1)
          pgs.renderAtTimestamp(video.currentTime + pgs.timeOffset)
        }
        return settle()
      }

      const [{ default: Renderer }, first] = await Promise.all([
        import('jassub'),
        track.whole
          ? load('these subtitles').then((r) => r?.text() ?? null)
          : fetch(track.url).then((r) => (r.ok ? r.text() : null)).catch(() => null),
      ])
      if (cancelled) return settle()
      if (first === null) {
        noteSubtitles(stream.id, { what: 'first load failed', track: track.index, live: !track.whole })
        if (track.whole) return settle()
      }
      const whole = first ?? NO_LINES_YET

      fontsIn.current = new Set()
      fontsLoading.current = Promise.resolve()
      const renderer = new Renderer({
        video,
        subContent: whole,
        workerUrl: jassubWorkerUrl,
        wasmUrl: jassubWasmUrl,
        modernWasmUrl: jassubModernWasmUrl,
        prescaleFactor: 0.8,
        maxRenderHeight: 1080,
        timeOffset: -lookRef.current.delay,
      })
      instance.current = renderer
      noteSubtitles(stream.id, { what: 'renderer', track: track.index, at: Math.round(video.currentTime) })

      try {
        await renderer.ready
      } catch (err) {
        console.error('subtitle renderer failed to start:', err)
        noteSubtitles(stream.id, { what: 'renderer failed', err: String(err) })
        if (!cancelled) onProblem?.("Subtitles can't be shown in this browser")
      }
      if (cancelled) return

      const resync = () => {
        if (video.ownerDocument.visibilityState !== 'visible') return
        if (!video.videoWidth || !video.videoHeight) return
        void renderer
          .manualRender(
            {
              mediaTime: video.currentTime,
              width: video.videoWidth,
              height: video.videoHeight,
              expectedDisplayTime: performance.now(),
            },
            true,
          )
          ?.catch(() => {})
      }
      const shownIn = video.ownerDocument
      shownIn.addEventListener('visibilitychange', resync)
      video.addEventListener('seeked', resync)
      const elsewhere = video.ownerDocument.defaultView
      let refit = 0
      const follow = () => {
        if (!elsewhere) return
        const canvas = video.parentElement?.querySelector<HTMLCanvasElement>('canvas.JASSUB')
        if (canvas && video.videoWidth && video.videoHeight) {
          const ratio = video.videoWidth / video.videoHeight
          const width = Math.min(video.clientWidth, video.clientHeight * ratio)
          const height = width / ratio
          canvas.style.width = `${Math.round(width)}px`
          canvas.style.height = `${Math.round(height)}px`
          canvas.style.left = `${video.offsetLeft + (video.clientWidth - width) / 2}px`
          canvas.style.top = `${video.offsetTop + (video.clientHeight - height) / 2}px`
        }
        elsewhere.clearTimeout(refit)
        refit = elsewhere.setTimeout(() => void renderer.resize().catch(() => {}), pipSettleMs)
      }
      const sized = elsewhere && elsewhere !== window ? new elsewhere.ResizeObserver(follow) : null
      sized?.observe(video)
      detach = () => {
        shownIn.removeEventListener('visibilitychange', resync)
        video.removeEventListener('seeked', resync)
        sized?.disconnect()
        elsewhere?.clearTimeout(refit)
      }
      repaint.current = resync
      if (japaneseLines(track.language, whole)) {
        void giveJapaneseFont(renderer)
          .then(() => !cancelled && resync())
          .catch(() => {})
      }

      let originals: ASSStyle[] | null = null
      let height = scriptHeight(whole)
      const lookKey = (scale: number, preset: string, raised: boolean, lift: number) =>
        `${scale}|${preset}|${raised}|${lift}|${height}`
      let applied = ''
      restyle.current = async () => {
        const { scale, preset = '', raised = false, lift = 0 } = lookRef.current
        const key = lookKey(scale, preset, raised, lift)
        if (key === applied || cancelled) return
        applied = key
        const rise = Math.round(lift * height)
        try {
          const worker = renderer.renderer
          originals ??= await worker.getStyles()
          if (!originals.length) originals = null
          await Promise.all(
            (originals ?? []).map(async (s, i) => {
              if (TYPESET_STYLE.test(s.Name)) return
              const styled = restyleASS({ ...s, FontSize: s.FontSize * scale }, preset, raised)
              await worker.setStyle(rise > 0 && styled.Alignment <= 3 ? { ...styled, MarginV: styled.MarginV + rise } : styled, i)
            }),
          )
          await worker._wasm
            .setMargin(0, 1, 0, 0)
            .then(() => worker._wasm.setMargin(0, 0, 0, 0))
            .catch(() => {})
        } catch (err) {
          if (applied === key) applied = ''
          throw err
        }
        resync()
        for (const ms of [300, 1500]) setTimeout(() => !cancelled && video.paused && resync(), ms)
      }
      resync()
      void restyle.current().catch(() => {})
      drawing.current = drawn
      void catchUp().catch(() => {})

      if (!track.whole) {
        void keepFilling(renderer, track.url, video, () => cancelled, (text) => {
          height = scriptHeight(text)
          originals = null
          applied = lookKey(1, '', false, 0)
          void restyle.current?.().catch(() => {})
        }, (detail) => noteSubtitles(stream.id, detail), () => onProblem?.("Couldn't load the subtitles. Still trying.")).catch(() => {})
      }
    })()

    return () => {
      cancelled = true
      detach?.()
      restyle.current = null
      repaint.current = null
      drawing.current = ''
      destroying.current = instance.current ? Promise.resolve(instance.current.destroy()).catch(() => {}) : undefined
      instance.current = null
      pictures.current?.dispose()
      pictures.current = null
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [video, stream, trackIndex, rebuild, surface])

  useEffect(() => {
    if (pictures.current) pictures.current.timeOffset = -look.delay
    if (!instance.current) return
    instance.current.timeOffset = -look.delay
    repaint.current?.()
  }, [look.delay])

  useEffect(() => {
    void restyle.current?.().catch(() => {})
  }, [look.scale, look.preset, look.raised, look.lift])

  const track = trackIndex === null ? undefined : stream?.subtitles?.find((t) => t.index === trackIndex)
  return !stream || !track || readyFor === `${stream.id}|${track.index}`
}

function dialogues(ass: string): string[] {
  return ass.match(/^Dialogue:.*$/gm)?.map((line) => line.trimEnd()) ?? []
}

const CUE_GAP = 30

function coverageFrom(ass: string, from: number): number {
  const cues: Array<[number, number]> = []
  for (const m of ass.matchAll(
    /^Dialogue:\s*[^,]*,(\d+):(\d+):(\d+(?:\.\d+)?),(\d+):(\d+):(\d+(?:\.\d+)?)/gm,
  )) {
    const start = Number(m[1]) * 3600 + Number(m[2]) * 60 + Number(m[3])
    const end = Number(m[4]) * 3600 + Number(m[5]) * 60 + Number(m[6])
    cues.push([start, end])
  }
  cues.sort((a, b) => a[0] - b[0])

  let reach = from
  for (const [start, end] of cues) {
    if (start > reach + CUE_GAP) break
    if (end > reach) reach = end
  }
  return reach
}

const NO_LINES_YET = `[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,72,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,3,1,2,60,60,50,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
`
const FILL_SOON = 5_000
const FILL_FRESH = 1_000
const FILL_EVERY = 15_000
const FILL_QUIET = 45_000
const FILL_AHEAD = 120
const FILL_FAILURES = 8

function bufferedEnd(video: HTMLVideoElement): number {
  const at = video.currentTime
  for (let i = 0; i < video.buffered.length; i++) {
    if (video.buffered.start(i) <= at + 0.5 && video.buffered.end(i) >= at) return video.buffered.end(i)
  }
  return at
}

export async function untilWatching(video: HTMLVideoElement | null, cancelled: () => boolean) {
  while (!cancelled() && ((video?.ownerDocument ?? document).visibilityState !== 'visible' || (video && video.paused))) {
    await new Promise((r) => setTimeout(r, 1000))
  }
}

async function keepFilling(
  renderer: { renderer?: { setTrack?: (content: string) => unknown } },
  url: string,
  video: HTMLVideoElement,
  cancelled: () => boolean,
  onTrack: (text: string) => void,
  note: (detail: Record<string, unknown>) => void,
  tellMissing: () => void,
) {
  const worker = renderer.renderer
  if (!worker?.setTrack) return

  let loaded = ''
  let quiet = 0
  let askedUpTo = 0
  let failing = ''
  let missingNoted = false
  let failures = 0
  const failed = (why: string) => {
    if (!loaded && ++failures === FILL_FAILURES) tellMissing()
    if (why !== failing) note({ what: 'fill failed', why, at: Math.round(video.currentTime) })
    failing = why
  }

  for (let attempt = 0; !cancelled(); attempt++) {
    const near = coverageFrom(loaded, video.currentTime) - video.currentTime < FILL_AHEAD
    const wait = near ? (quiet >= 6 ? FILL_EVERY : FILL_SOON) : quiet >= 3 ? FILL_QUIET : FILL_EVERY
    const began = Date.now()
    await new Promise<void>((r) => {
      let soon = 0
      const done = () => {
        clearTimeout(timer)
        clearTimeout(soon)
        video.removeEventListener('seeked', done)
        video.removeEventListener('progress', grew)
        r()
      }
      const grew = () => {
        if (soon || bufferedEnd(video) < askedUpTo + 1) return
        soon = window.setTimeout(done, Math.max(0, FILL_FRESH - (Date.now() - began)))
      }
      const timer = setTimeout(done, wait)
      video.addEventListener('seeked', done, { once: true })
      video.addEventListener('progress', grew)
      grew()
    })
    askedUpTo = bufferedEnd(video)
    await untilWatching(video, cancelled)
    if (cancelled()) return

    try {
      const res = await fetch(`${url}?fill=${attempt}&at=${Math.floor(video.currentTime)}`)
      if (!res.ok) {
        failed(`status ${res.status}`)
        if (res.status === 404) return
        quiet++
        continue
      }

      failures = 0
      const complete = res.headers.get('X-Yoru-Complete') === 'true'
      const text = await res.text()
      const incoming = dialogues(text)
      const known = new Set(dialogues(loaded))
      const fresh = incoming.filter((line) => !known.has(line))
      if (fresh.length) {
        const covers = new Set(incoming.filter((line) => known.has(line))).size === known.size
        if (!covers && !missingNoted) {
          missingNoted = true
          note({ what: 'lines missing', had: known.size, got: incoming.length, at: Math.round(video.currentTime) })
        }
        const next = covers ? text : `${loaded.trimEnd()}\n${fresh.join('\n')}\n`
        try {
          await worker.setTrack(next)
        } catch (err) {
          failed(`track rejected: ${String(err)}`)
          if (loaded) await worker.setTrack(loaded)
          quiet++
          continue
        }
        loaded = next
        quiet = 0
        failing = ''
        onTrack(next)
      } else {
        quiet++
      }
      if (complete) {
        note({ what: 'complete', lines: dialogues(loaded).length })
        return
      }
    } catch (err) {
      failed(String(err))
    }
  }
}

export function useEmbeddedFonts(fontsUrl?: string, generation = 0): string[] | null {
  const [answer, setAnswer] = useState<{ url: string; fonts: string[] }>()

  useEffect(() => {
    if (!fontsUrl) return
    const answered = (fonts: string[]) =>
      setAnswer((prev) =>
        prev?.url === fontsUrl && prev.fonts.join('|') === fonts.join('|') ? prev : { url: fontsUrl, fonts },
      )

    let cancelled = false
    let attempts = 0

    const poll = async () => {
      if (cancelled) return
      if (attempts++ > 40) {
        setAnswer((prev) => (prev?.url === fontsUrl ? prev : { url: fontsUrl, fonts: [] }))
        return
      }
      try {
        const res = await fetch(fontsUrl, { credentials: 'same-origin' })
        const body = (await res.json()) as {
          ready: boolean
          fonts: Array<{ url: string }>
        }
        if (cancelled) return
        if (body.ready) {
          answered(body.fonts.map((f) => f.url))
          return
        }
      } catch {}
      window.setTimeout(poll, Math.min(2000, 250 * 2 ** (attempts - 1)))
    }

    void poll()
    return () => {
      cancelled = true
    }
  }, [fontsUrl, generation])

  if (!fontsUrl) return NO_FONTS
  return answer?.url === fontsUrl ? answer.fonts : null
}

const NO_FONTS: string[] = []

export type SkipName = 'opening' | 'ending' | 'recap' | 'preview' | 'eyecatch' | 'chapter'

export function skipKind(kind: string): SkipName | undefined {
  const k = kind.toLowerCase()
  if (k === 'op' || k === 'mixed-op') return 'opening'
  if (k === 'ed' || k === 'mixed-ed') return 'ending'
  if (k === 'recap') return 'recap'
  if (k === 'preview') return 'preview'
  if (k === 'eyecatch') return 'eyecatch'
  if (k === 'skip') return 'chapter'
  return undefined
}

export type AutoSkip = { op: boolean; ed: boolean; recap: boolean; preview: boolean; chapter?: boolean }

function wanted(kind: SkipName | undefined, on: AutoSkip): boolean {
  switch (kind) {
    case 'opening':
      return on.op
    case 'ending':
      return on.ed
    case 'recap':
      return on.recap
    case 'preview':
    case 'eyecatch':
      return on.preview
    case 'chapter':
      return on.chapter !== false
    default:
      return false
  }
}

export type Skipped = { range: SkipRange; at: number; byHand?: boolean }

export const SKIPPED_GUARD = 500

const SKIPPED_FOR = 5000

export function useAutoSkip(
  video: HTMLVideoElement | null,
  ranges: SkipRange[],
  enabled: AutoSkip,
  onKept?: (range: SkipRange) => void,
  episode?: string,
) {
  const skipped = useRef<Set<string>>(new Set())
  const [last, setLast] = useState<Skipped | null>(null)
  const pending = useRef<SkipRange | null>(null)
  const onKeptRef = useRef(onKept)
  useEffect(() => {
    onKeptRef.current = onKept
  })
  const offer = useCallback((next: Skipped) => {
    if (pending.current) onKeptRef.current?.(pending.current)
    pending.current = next.range
    setLast(next)
  }, [])

  const skippedIn = useRef<string | undefined>(undefined)
  useEffect(() => {
    if (!episode || skippedIn.current === episode) return
    skippedIn.current = episode
    skipped.current.clear()
    if (pending.current) onKeptRef.current?.(pending.current)
    pending.current = null
    setLast(null)
  }, [episode])

  useEffect(() => {
    if (!video || ranges.length === 0) return

    const onTime = () => {
      if (video.readyState === HTMLMediaElement.HAVE_NOTHING) return
      const t = video.currentTime
      for (const range of ranges) {
        if (!range?.kind || !wanted(skipKind(range.kind), enabled)) continue

        const key = `${range.kind}-${range.start}`
        if (skipped.current.has(key)) continue
        if (t >= range.start && t < range.end - 0.4) {
          skipped.current.add(key)
          jump(video, range.end)
          offer({ range, at: Date.now() })
          return
        }
      }
    }

    video.addEventListener('timeupdate', onTime)
    return () => video.removeEventListener('timeupdate', onTime)
  }, [video, ranges, enabled, offer])

  useEffect(() => {
    if (!last) return
    const id = window.setTimeout(() => {
      if (pending.current) onKeptRef.current?.(pending.current)
      pending.current = null
      setLast(null)
    }, SKIPPED_FOR)
    return () => window.clearTimeout(id)
  }, [last])

  useEffect(() => {
    if (!video) return
    const onSeeking = () => {
      const skippedTo = Math.min(pending.current?.end ?? 0, video.duration || Infinity)
      if (video.currentTime < skippedTo - 0.5) pending.current = null
    }
    video.addEventListener('seeking', onSeeking)
    return () => video.removeEventListener('seeking', onSeeking)
  }, [video])

  const dismiss = useCallback(() => {
    pending.current = null
    setLast(null)
  }, [])
  const note = useCallback(
    (range: SkipRange) => {
      skipped.current.add(`${range.kind}-${range.start}`)
      offer({ range, at: Date.now(), byHand: true })
    },
    [offer],
  )
  return { skipped: episode ? last : null, dismiss, note }
}

export function useDocumentPiP(container: HTMLElement | null) {
  const [active, setActive] = useState(false)
  const [win, setWin] = useState<Window | null>(null)
  const comeBack = useRef<(() => void) | null>(null)
  const supported =
    typeof window !== 'undefined' && 'documentPictureInPicture' in window

  const toggle = async () => {
    if (!supported || !container) return

    const dpip = (window as unknown as {
      documentPictureInPicture: {
        window: Window | null
        requestWindow: (o: { width: number; height: number }) => Promise<Window>
      }
    }).documentPictureInPicture

    if (dpip.window) {
      window.focus()
      comeBack.current?.()
      dpip.window.close()
      return
    }

    const pip = await dpip.requestWindow(pipSize(container))

    for (const sheet of Array.from(document.styleSheets)) {
      if (sheet.href) {
        const link = pip.document.createElement('link')
        link.rel = 'stylesheet'
        link.href = sheet.href
        pip.document.head.append(link)
        continue
      }
      try {
        const style = pip.document.createElement('style')
        style.textContent = Array.from(sheet.cssRules)
          .map((rule) => rule.cssText)
          .join('')
        pip.document.head.append(style)
      } catch {}
    }
    pip.document.title = document.title
    pip.document.body.style.margin = '0'
    pip.document.body.style.background = '#000'
    for (const name of ['data-theme', 'data-black']) {
      const value = document.documentElement.getAttribute(name)
      if (value !== null) pip.document.documentElement.setAttribute(name, value)
    }
    pip.document.documentElement.style.height = '100%'
    pip.document.body.style.height = '100%'

    const placeholder = document.createElement('div')
    placeholder.style.cssText = [
      'width:100%',
      'aspect-ratio:16/9',
      'display:grid',
      'place-items:center',
      'background:#000',
      'border-radius:0.75rem',
      'color:#8891a5',
      'font-size:0.875rem',
    ].join(';')
    placeholder.textContent = 'Playing in picture in picture'

    container.replaceWith(placeholder)
    container.style.setProperty('height', '100%')
    pip.document.body.style.overflow = 'hidden'
    pip.document.body.append(container)
    setActive(true)
    setWin(pip)
    setFloating(true)

    let settle = 0
    pip.addEventListener('resize', () => {
      container.style.setProperty('opacity', '0.99')
      pip.clearTimeout(settle)
      settle = pip.setTimeout(() => container.style.removeProperty('opacity'), pipSettleMs)
    })

    const back = () => {
      if (comeBack.current !== back) return
      comeBack.current = null
      pip.clearTimeout(settle)
      container.style.removeProperty('opacity')
      container.style.removeProperty('height')
      placeholder.replaceWith(container)
      setActive(false)
      setWin(null)
      setFloating(false)
    }
    comeBack.current = back
    pip.addEventListener('pagehide', back)
  }

  useEffect(() => {
    return () => {
      const w = (window as unknown as { documentPictureInPicture?: { window: Window | null } })
        .documentPictureInPicture?.window
      w?.close()
    }
  }, [])

  return { supported, active, toggle, window: win }
}

type WebkitVideo = HTMLVideoElement & {
  webkitSetPresentationMode?: (mode: 'inline' | 'picture-in-picture' | 'fullscreen') => void
  webkitPresentationMode?: string
}

export function useVideoPiP(video: HTMLVideoElement | null) {
  const [active, setActive] = useState(false)
  const v: WebkitVideo | null = video
  const supported =
    !!v && ((document.pictureInPictureEnabled && !v.disablePictureInPicture) || typeof v.webkitSetPresentationMode === 'function')
  useEffect(() => {
    if (!v) return
    const on = () => setActive(true)
    const off = () => setActive(false)
    const mode = () => setActive(v.webkitPresentationMode === 'picture-in-picture')
    v.addEventListener('enterpictureinpicture', on)
    v.addEventListener('leavepictureinpicture', off)
    v.addEventListener('webkitpresentationmodechanged', mode)
    return () => {
      v.removeEventListener('enterpictureinpicture', on)
      v.removeEventListener('leavepictureinpicture', off)
      v.removeEventListener('webkitpresentationmodechanged', mode)
    }
  }, [v])
  const toggle = async () => {
    if (!v) return
    if (document.pictureInPictureElement) return document.exitPictureInPicture().catch(() => {})
    if (document.pictureInPictureEnabled && v.requestPictureInPicture) {
      await v.requestPictureInPicture().catch(() => {})
      return
    }
    v.webkitSetPresentationMode?.(v.webkitPresentationMode === 'picture-in-picture' ? 'inline' : 'picture-in-picture')
  }
  return { supported, active, toggle }
}

export function useSystemFullscreen(video: HTMLVideoElement | null) {
  const [active, setActive] = useState(false)
  useEffect(() => {
    if (!video) return
    const on = () => setActive(true)
    const off = () => setActive(false)
    video.addEventListener('webkitbeginfullscreen', on)
    video.addEventListener('webkitendfullscreen', off)
    return () => {
      video.removeEventListener('webkitbeginfullscreen', on)
      video.removeEventListener('webkitendfullscreen', off)
    }
  }, [video])
  return active
}

const pipMinWidth = 320
const pipMaxWidth = 800
const pipSettleMs = 250

function pipSize(container: HTMLElement) {
  const video = container.querySelector('video')
  const ratio =
    video && video.videoWidth > 0 && video.videoHeight > 0
      ? video.videoWidth / video.videoHeight
      : 16 / 9

  const availableWidth = window.screen?.availWidth || window.innerWidth || 1280
  const availableHeight = window.screen?.availHeight || window.innerHeight || 720
  const width = Math.round(
    Math.min(pipMaxWidth, Math.max(pipMinWidth, availableWidth * 0.35), availableHeight * 0.45 * ratio),
  )
  return { width, height: Math.round(width / ratio) }
}

export interface Sheet {
  ready: boolean
  interval: number
  columns: number
  rows: number
  count: number
  width: number
  height: number
  url: string
  partial?: boolean
  have?: string
  version?: number
  working?: boolean
}

const SHEET_MISSING_TRIES = 8

export function useThumbnails(streamId?: string, video?: HTMLVideoElement | null): Sheet | undefined {
  const [found, setFound] = useState<{ stream: string; sheet: Sheet }>()

  useEffect(() => {
    if (!streamId) return

    let timer = 0
    let cancelled = false
    const opened = Date.now()

    let asked = false
    let fast = true
    let missing = 0
    const again = () => {
      if (cancelled) return
      fast = false
      timer = window.setTimeout(ask, 15_000)
    }
    const ask = async () => {
      try {
        while (asked && !cancelled && (video?.ownerDocument ?? document).hidden) await new Promise((r) => setTimeout(r, 1000))
        asked = true
        if (cancelled) return
        const res = await fetch(`/api/stream/${streamId}/thumbnails`)
        if (cancelled) return
        if (!res.ok) {
          if (res.status === 404 && video?.paused) await untilWatching(video, () => cancelled)
          if (res.status !== 404 || ++missing <= SHEET_MISSING_TRIES) again()
          return
        }
        missing = 0
        const body = (await res.json()) as Omit<Sheet, 'url'>
        if (cancelled || !body.interval) return

        if (body.ready) {
          const url = `/api/stream/${streamId}/thumbs.jpg?at=${opened}&v=${body.partial ? (body.version ?? 0) : 'whole'}`
          setFound((was) => (was?.stream === streamId && was.sheet.url === url ? was : { stream: streamId, sheet: { ...body, url } }))
          if (!body.partial) return
        }
        fast = !!body.working || (!body.ready && Date.now() - opened < 20_000)
        timer = window.setTimeout(ask, fast ? 1500 : 15_000)
      } catch {
        again()
      }
    }
    void ask()

    return () => {
      cancelled = true
      window.clearTimeout(timer)
      setFound(undefined)
    }
  }, [streamId, video])

  return found && found.stream === streamId ? found.sheet : undefined
}

export function useDrawnSheet(sheet?: Sheet): Sheet | undefined {
  const [drawn, setDrawn] = useState(sheet)
  useEffect(() => {
    if (!sheet || sheet.url === drawn?.url) return
    let live = true
    const show = () => live && setDrawn(sheet)
    const picture = new Image()
    picture.src = sheet.url
    picture.decode().then(show, show)
    return () => {
      live = false
    }
  }, [sheet, drawn?.url])
  const stream = (s?: Sheet) => s?.url.split('?')[0]
  return sheet && drawn && stream(drawn) === stream(sheet) ? drawn : sheet
}

export function useFreshFrames(video: HTMLVideoElement | null, enabled: boolean): boolean {
  const [fresh, setFresh] = useState(false)

  useEffect(() => {
    if (!video || !enabled) return

    const request = video.requestVideoFrameCallback?.bind(video)
    if (!request) return

    let handle = 0
    let cancelled = false
    let shown = false

    const onFrame = () => {
      if (cancelled) return
      if (!shown) {
        shown = true
        setFresh(true)
      }
      handle = request(onFrame)
    }
    handle = request(onFrame)
    if (video.paused && !video.seeking && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) {
      shown = true
      setFresh(true)
    }

    const stale = () => {
      shown = false
      setFresh(false)
    }
    video.addEventListener('seeking', stale)
    video.addEventListener('emptied', stale)

    return () => {
      cancelled = true
      video.cancelVideoFrameCallback?.(handle)
      video.removeEventListener('seeking', stale)
      video.removeEventListener('emptied', stale)
      setFresh(false)
    }
  }, [video, enabled])

  return fresh
}
