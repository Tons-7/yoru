import { useEffect, useEffectEvent, useRef, useState, useSyncExternalStore } from 'react'
import type { Anime4KPipeline } from 'anime4k-webgpu'
import { readKey, writeKey } from '../lib/storage'
import { api } from '../lib/api'
import {
  claimCanvas,
  loadedSmoothDevice,
  ownsCanvas,
  prepareSmooth,
  presentSmooth,
  recording,
  setCanvasRedraw,
  smoothDevice,
  SmoothMissing,
  touchDevice,
  videoCopier,
  type SmoothFiles,
  type SmoothRate,
  type SmoothState,
} from './smooth'

export function webgpuAvailable(): boolean {
  return typeof navigator !== 'undefined' && 'gpu' in navigator
}

export type UpscaleTier = 'light' | 'balanced' | 'full'
export type DeviceUpscale = 'auto' | 'off' | UpscaleTier
export type AutoTier = UpscaleTier | 'off'

const DEVICE_KEY = 'yoru.anime4k'
const TIERS: ReadonlySet<string> = new Set(['light', 'balanced', 'full'])
const CLIMB_FIRST_MS = 5 * 60_000
const CLIMB_MOST_MS = 2 * 60 * 60_000
const CLIMB_FAILED_MS = 60_000

writeKey('yoru.anime4k.auto', null)

export function deviceUpscale(): DeviceUpscale {
  const v = readKey(DEVICE_KEY)
  if (v === 'on') return 'full'
  return v === 'off' || TIERS.has(v ?? '') ? (v as DeviceUpscale) : 'auto'
}
export const setDeviceUpscale = (choice: DeviceUpscale) => writeKey(DEVICE_KEY, choice === 'auto' ? null : choice)

let learned: { tier: AutoTier; at: number } | null = null
let climbWait = CLIMB_FIRST_MS
let climbedAt = -Infinity
const tierListeners = new Set<() => void>()
const learn = (next: typeof learned) => {
  learned = next
  for (const listener of tierListeners) listener()
}
const watchTier = (listener: () => void) => {
  tierListeners.add(listener)
  return () => {
    tierListeners.delete(listener)
  }
}
export const useAutoTier = () => useSyncExternalStore(watchTier, () => learned?.tier ?? null)

export function stepAutoDown(tier: AutoTier) {
  if (Date.now() - climbedAt < CLIMB_FAILED_MS) {
    climbWait = Math.min(climbWait * 2, CLIMB_MOST_MS)
    climbedAt = -Infinity
  }
  learn({ tier, at: Date.now() })
}

export function forgetAutoTier() {
  climbWait = CLIMB_FIRST_MS
  climbedAt = -Infinity
  learn(null)
}

const climbIn = () => (learned ? Math.max(0, learned.at + climbWait - Date.now()) : 0)

function climbAuto(from: AutoTier) {
  if (learned?.tier !== from) return
  climbedAt = Date.now()
  const up = raiseTier(from)
  learn(up === 'full' ? null : { tier: up, at: climbedAt })
}

export const lowerTier = (tier: UpscaleTier): AutoTier => (tier === 'full' ? 'balanced' : tier === 'balanced' ? 'light' : 'off')
const raiseTier = (tier: AutoTier): UpscaleTier => (tier === 'off' ? 'light' : tier === 'light' ? 'balanced' : 'full')

export function upscaleHere(choice: DeviceUpscale, shared: boolean, settled: AutoTier | null) {
  const fallback: UpscaleTier = touchDevice() ? 'light' : 'full'
  if (choice === 'off') return { enabled: false, tier: fallback, auto: false }
  if (choice !== 'auto') return { enabled: true, tier: choice, auto: false }
  const tier = settled === 'off' ? 'light' : (settled ?? fallback)
  return { enabled: shared && !touchDevice() && settled !== 'off', tier, auto: true }
}

type Mode = 'A' | 'B' | 'C' | 'A+A' | 'B+B' | 'C+A'
type Size = { width: number; height: number }
type Lib = typeof import('anime4k-webgpu')

function chain(lib: Lib, device: GPUDevice, input: GPUTexture, native: Size, target: Size, mode: Mode, tier: UpscaleTier) {
  const out: Anime4KPipeline[] = []
  let texture = input
  const add = (p: Anime4KPipeline) => {
    out.push(p)
    texture = p.getOutputTexture()
  }
  const here = () => ({ device, inputTexture: texture })

  let size = native
  if (target.width < native.width * 0.85) {
    add(new lib.Downscale({ ...here(), targetDimensions: target }))
    size = target
  }

  if (tier === 'full') {
    const presets = { A: lib.ModeA, B: lib.ModeB, C: lib.ModeC, 'A+A': lib.ModeAA, 'B+B': lib.ModeBB, 'C+A': lib.ModeCA }
    add(new presets[mode]({ ...here(), nativeDimensions: size, targetDimensions: target }))
    return out
  }

  const grows = target.width > size.width * 1.2 && target.height > size.height * 1.2
  const upscale = () => {
    add(new lib.CNNx2M(here()))
    if (target.width < size.width * 2) add(new lib.Downscale({ ...here(), targetDimensions: target }))
  }

  if (tier === 'light') {
    add(new lib.DoG(here()))
    if (grows) upscale()
    return out
  }

  const Restore = mode.startsWith('B') ? lib.CNNSoftM : lib.CNNM
  add(new lib.ClampHighlights(here()))
  if (mode !== 'C' && mode !== 'C+A') add(new Restore(here()))
  if (grows) upscale()
  if (mode === 'A+A' || mode === 'B+B') add(new Restore(here()))
  if (mode === 'C+A') add(new lib.CNNM(here()))
  return out
}

const PRESENT = /* wgsl */ `
struct Out { @builtin(position) pos: vec4f, @location(0) uv: vec2f }
@vertex fn vert_main(@builtin(vertex_index) i: u32) -> Out {
  var quad = array<vec2f, 6>(vec2f(-1, -1), vec2f(1, -1), vec2f(-1, 1), vec2f(-1, 1), vec2f(1, -1), vec2f(1, 1));
  var o: Out;
  o.pos = vec4f(quad[i], 0, 1);
  o.uv = vec2f((quad[i].x + 1) / 2, (1 - quad[i].y) / 2);
  return o;
}
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var tex: texture_2d<f32>;
@fragment fn main(@location(0) uv: vec2f) -> @location(0) vec4f { return textureSample(tex, samp, uv); }
`

const pickMode = (mode: string | undefined): Mode => {
  const key = mode?.toUpperCase() as Mode
  return ['A', 'B', 'C', 'A+A', 'B+B', 'C+A'].includes(key) ? key : 'A'
}

async function newDevice(): Promise<GPUDevice> {
  const adapter = await navigator.gpu.requestAdapter()
  if (!adapter) throw new Error('WebGPU not supported')
  return adapter.requestDevice()
}

const SPARE_MS = 60_000
let spare: { device: Promise<GPUDevice | null>; lost: boolean; timer: number } | null = null

function takeSpare(): Promise<GPUDevice | null> {
  const held = spare
  spare = null
  if (!held) return Promise.resolve(null)
  clearTimeout(held.timer)
  return held.device.then((device) => (device && !held.lost ? device : null))
}

function releaseSpare() {
  void takeSpare().then((device) => device?.destroy())
}

const warmed = new WeakMap<GPUDevice, Set<string>>()
const heldWarm: unknown[] = []

function compilingAside(device: GPUDevice): GPUDevice {
  const stand = { getBindGroupLayout: () => ({}) }
  return new Proxy(device, {
    get(target, prop) {
      if (prop === 'createComputePipeline') {
        return (d: GPUComputePipelineDescriptor) => {
          heldWarm.push(target.createComputePipelineAsync(d).catch(() => null))
          return stand
        }
      }
      if (prop === 'createRenderPipeline') {
        return (d: GPURenderPipelineDescriptor) => {
          heldWarm.push(target.createRenderPipelineAsync(d).catch(() => null))
          return stand
        }
      }
      if (prop === 'createBindGroup') return () => ({})
      const v = Reflect.get(target, prop, target)
      return typeof v === 'function' ? v.bind(target) : v
    },
  })
}

function warmChain(lib: Lib, device: GPUDevice, mode: Mode, tier: UpscaleTier, native: Size, target: Size): Promise<unknown> {
  const from = heldWarm.length
  const scratch = recording(device)
  const input = scratch.device.createTexture({
    size: [native.width, native.height, 1],
    format: 'rgba16float',
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
  })
  try {
    chain(lib, compilingAside(scratch.device), input, native, target, mode, tier)
  } finally {
    scratch.release()
  }
  heldWarm.push(device.createRenderPipelineAsync(presentPipeline(device).descriptor).catch(() => null))
  return Promise.all(heldWarm.slice(from))
}

function warmUp(lib: Lib, device: GPUDevice, mode: Mode, tier: UpscaleTier) {
  const key = `${mode}/${tier}`
  const done = warmed.get(device) ?? new Set<string>()
  if (done.has(key)) return
  done.add(key)
  warmed.set(device, done)
  try {
    void warmChain(lib, device, mode, tier, { width: 320, height: 180 }, { width: 480, height: 270 })
  } catch {
    done.delete(key)
  }
}

function spareDevice(): Promise<GPUDevice | null> {
  if (!spare) {
    const held: { device: Promise<GPUDevice | null>; lost: boolean; timer: number } = {
      device: newDevice().catch(() => null),
      lost: false,
      timer: window.setTimeout(() => spare === held && releaseSpare(), SPARE_MS),
    }
    void held.device.then((device) => device?.lost.then(() => (held.lost = true)))
    spare = held
  }
  return spare.device
}

async function readyToSwitch(mode: Mode, tier: UpscaleTier, native: Size, target: Size) {
  const lib = await import('anime4k-webgpu')
  const device = loadedSmoothDevice() ?? (await spareDevice())
  if (device) await warmChain(lib, device, mode, tier, native, target)
}

function prepareAnime4K(mode: string, tier: UpscaleTier, shared: boolean) {
  if (!webgpuAvailable()) return
  const picked = pickMode(mode)
  if (shared) releaseSpare()
  const device = shared ? smoothDevice() : spareDevice()
  void Promise.all([import('anime4k-webgpu'), device])
    .then(([lib, gpu]) => gpu && warmUp(lib, gpu, picked, tier))
    .catch(() => {})
}

function presentPipeline(device: GPUDevice) {
  const layout = device.createBindGroupLayout({
    entries: [
      { binding: 1, visibility: GPUShaderStage.FRAGMENT, sampler: {} },
      { binding: 2, visibility: GPUShaderStage.FRAGMENT, texture: {} },
    ],
  })
  const shader = device.createShaderModule({ code: PRESENT })
  const descriptor: GPURenderPipelineDescriptor = {
    layout: device.createPipelineLayout({ bindGroupLayouts: [layout] }),
    vertex: { module: shader, entryPoint: 'vert_main' },
    fragment: { module: shader, entryPoint: 'main', targets: [{ format: navigator.gpu.getPreferredCanvasFormat() }] },
    primitive: { topology: 'triangle-list' },
  }
  return { layout, descriptor }
}

async function present(
  video: HTMLVideoElement,
  canvas: HTMLCanvasElement,
  build: (device: GPUDevice, input: GPUTexture) => Anime4KPipeline[],
  onBroken: (err: unknown) => void,
) {
  const borrowed = loadedSmoothDevice()
  const device = borrowed ?? (await takeSpare()) ?? (await newDevice())
  const made = borrowed ? recording(borrowed) : null
  const release = () => (made ? made.release() : device.destroy())
  try {
    return presentOn(device, made?.device ?? device, video, canvas, build, release, onBroken)
  } catch (err) {
    release()
    throw err
  }
}

function presentOn(
  device: GPUDevice,
  resources: GPUDevice,
  video: HTMLVideoElement,
  canvas: HTMLCanvasElement,
  build: (device: GPUDevice, input: GPUTexture) => Anime4KPipeline[],
  release: () => void,
  onBroken: (err: unknown) => void,
) {
  const context = canvas.getContext('webgpu')
  if (!context) throw new Error('no WebGPU canvas context')
  const format = navigator.gpu.getPreferredCanvasFormat()
  context.configure({ device, format, alphaMode: 'premultiplied' })
  const token = claimCanvas(canvas)

  const { videoWidth: width, videoHeight: height } = video
  const input = resources.createTexture({
    size: [width, height, 1],
    format: 'rgba16float',
    usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
  })
  const pipelines = build(resources, input)
  const { layout, descriptor } = presentPipeline(device)
  const pipeline = device.createRenderPipeline(descriptor)
  const group = device.createBindGroup({
    layout,
    entries: [
      { binding: 1, resource: device.createSampler({ magFilter: 'linear', minFilter: 'linear' }) },
      { binding: 2, resource: pipelines[pipelines.length - 1].getOutputTexture().createView() },
    ],
  })

  let stopped = false
  let handle = 0
  let broken = 0
  const copyVideo = videoCopier(device, video, input)
  const render = () => {
    if (stopped) return
    if (video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) copyVideo()
    const encoder = device.createCommandEncoder()
    for (const p of pipelines) p.pass(encoder)
    const pass = encoder.beginRenderPass({
      colorAttachments: [
        {
          view: context.getCurrentTexture().createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 1 },
          loadOp: 'clear',
          storeOp: 'store',
        },
      ],
    })
    pass.setPipeline(pipeline)
    pass.setBindGroup(0, group)
    pass.draw(6)
    pass.end()
    device.queue.submit([encoder.finish()])
  }
  const frame = () => {
    if (stopped) return
    handle = video.requestVideoFrameCallback(frame)
    try {
      render()
      broken = 0
    } catch (err) {
      if (++broken < BROKEN_FRAMES) return
      video.cancelVideoFrameCallback(handle)
      onBroken(err)
    }
  }
  setCanvasRedraw(canvas, render)
  if (video.paused && !video.seeking && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) frame()
  else handle = video.requestVideoFrameCallback(frame)

  return {
    device,
    stop: () => {
      stopped = true
      video.cancelVideoFrameCallback(handle)
      if (ownsCanvas(canvas, token)) context.unconfigure()
      release()
    },
  }
}

const SLOW_FRAME_MS = 36
const SLOW_WINDOW = 72
const BROKEN_FRAMES = 10

function sizesFor(video: HTMLVideoElement): { native: Size; target: Size } {
  const native = { width: video.videoWidth, height: video.videoHeight }
  let { width, height } = window.screen
  if (touchDevice() && width < height !== native.width < native.height) [width, height] = [height, width]
  const fit = Math.min((width * devicePixelRatio) / native.width, (height * devicePixelRatio) / native.height)
  const scale = Math.min(2, fit)
  return { native, target: { width: Math.round(native.width * scale) & ~1, height: Math.round(native.height * scale) & ~1 } }
}

export type UpscaleState = 'off' | 'starting' | 'on' | 'unsupported' | 'failed'

let running: UpscaleState = 'off'
const runningListeners = new Set<() => void>()
const tellRunning = (next: UpscaleState) => {
  running = next
  for (const listener of runningListeners) listener()
}
const watchRunning = (listener: () => void) => {
  runningListeners.add(listener)
  return () => {
    runningListeners.delete(listener)
  }
}
export const useUpscaleRunning = () => useSyncExternalStore(watchRunning, () => running)

export function useAnime4K({
  video,
  canvas,
  enabled,
  mode: chosen,
  tier,
  source,
  onSlow,
  smooth,
  place,
}: {
  video: HTMLVideoElement | null
  canvas: HTMLCanvasElement | null
  place?: Window | null
  enabled: boolean
  mode: string
  tier: UpscaleTier
  source?: string
  onSlow?: () => void
  smooth?: { enabled: boolean; held: boolean; letters?: boolean; rate: SmoothRate; onSlow?: () => void }
}): { upscale: UpscaleState; smooth: SmoothState } {
  const mode = tier === 'light' ? 'A' : chosen
  const slow = useEffectEvent(() => onSlow?.())
  const smoothSlow = useEffectEvent(() => smooth?.onSlow?.())
  const upscaleSteps = useEffectEvent(() => !!onSlow)
  const smoothing = !!smooth?.enabled
  const held = smoothing && smooth?.held
  const letters = smoothing && !!smooth?.letters
  const pace: SmoothRate = smoothing ? (smooth?.rate ?? 'auto') : 'auto'
  const startingPace = useEffectEvent(() => pace)
  const live = useRef<{ setRate: (rate: SmoothRate) => void } | null>(null)
  useEffect(() => live.current?.setRate(pace), [pace])
  const [filesLanded, setFilesLanded] = useState(0)
  const retry = smoothing ? filesLanded : 0
  useEffect(() => {
    if (!webgpuAvailable()) return
    if (!enabled) releaseSpare()
    if (video && !video.paused && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) return
    if (smoothing) prepareSmooth()
    if (enabled) prepareAnime4K(mode, tier, smoothing)
  }, [video, smoothing, enabled, retry, mode, tier])
  useEffect(() => () => releaseSpare(), [])

  const lowered = useAutoTier()
  useEffect(() => {
    if (!lowered || !video || !webgpuAvailable()) return
    let gone = false
    const go = () => {
      if (!gone && upscaleSteps()) climbAuto(lowered)
    }
    const timer = window.setTimeout(() => {
      if (!upscaleSteps()) return
      if (!video.videoWidth) return go()
      const { native, target } = sizesFor(video)
      void readyToSwitch(pickMode(chosen), raiseTier(lowered), native, target)
        .catch(() => {})
        .finally(go)
    }, climbIn())
    return () => {
      gone = true
      clearTimeout(timer)
    }
  }, [video, lowered, chosen])

  const [generation, setGeneration] = useState(0)
  const revived = useRef(0)
  useEffect(() => {
    revived.current = 0
  }, [source])
  const reviveAfterLoss = () => {
    if (revived.current >= 1) return false
    revived.current++
    setGeneration((n) => n + 1)
    return true
  }

  const run = [video, canvas, place, enabled, mode, tier, generation, source, smoothing, held, letters, retry]
  type Ended = 'on' | 'failed'
  type SmoothEnded = Ended | 'missing'
  const [outcome, setOutcome] = useState<{ run: unknown[]; upscale: Ended; smooth: SmoothEnded }>()

  useEffect(() => {
    if ((!enabled && !smoothing) || !webgpuAvailable() || !video || !canvas) return

    let cancelled = false
    const gone = new AbortController()
    let stop: (() => void) | undefined
    const run = [video, canvas, place, enabled, mode, tier, generation, source, smoothing, held, letters, retry]
    const settle = (upscale: Ended, smooth: SmoothEnded) => setOutcome({ run, upscale, smooth })
    let smoothEnded: SmoothEnded = 'on'

    const start = async () => {
      if (!video.videoWidth) {
        await new Promise<void>((resolve) => {
          video.addEventListener('loadedmetadata', () => resolve(), { once: true, signal: gone.signal })
          gone.signal.addEventListener('abort', () => resolve(), { once: true })
        })
      }
      if (cancelled) return

      const lib = enabled ? await import('anime4k-webgpu') : null
      if (cancelled) return

      let build: ((gpu: GPUDevice, inputTexture: GPUTexture, shared?: boolean) => Anime4KPipeline[]) | undefined
      let sizes: { native: Size; target: Size } | undefined
      let switching = false
      const switchWhenReady = (next: AutoTier, go: () => void) => {
        if (switching || cancelled) return
        switching = true
        const warm = sizes && next !== 'off' ? readyToSwitch(pickMode(mode), next, sizes.native, sizes.target) : Promise.resolve()
        void warm.catch(() => {}).finally(() => {
          if (!cancelled) go()
        })
      }
      if (lib) {
        const { native, target } = sizesFor(video)
        canvas.setAttribute('width', String(target.width))
        canvas.setAttribute('height', String(target.height))
        sizes = { native, target }

        const picked = pickMode(mode)
        build = (gpu, inputTexture, shared) => {
          if (!shared) {
            void gpu.lost.then((info) => {
              if (cancelled) return
              if (info.reason !== 'destroyed' && reviveAfterLoss()) return
              settle('failed', 'failed')
            })
          }
          const pipelines = chain(lib, gpu, inputTexture, native, target, picked, tier)
          heldWarm.length = 0
          if (!shared) {
            timeFrames(gpu, pipelines[pipelines.length - 1], () => {
              if (!upscaleSteps()) return false
              switchWhenReady(lowerTier(tier), slow)
              return true
            })
          }
          return pipelines
        }
      }

      if (smoothing) {
        try {
          const shown = await presentSmooth({
            video,
            canvas,
            held,
            letters,
            rate: startingPace(),
            build,
            signal: gone.signal,
            onSlow: () => {
              if (cancelled) return
              if (build && upscaleSteps()) switchWhenReady(lowerTier(tier), slow)
              else if (build) switchWhenReady(tier, smoothSlow)
              else smoothSlow()
            },
            onLost: () => {
              if (cancelled || reviveAfterLoss()) return
              settle('failed', 'failed')
            },
          })
          if (cancelled) {
            shown.stop()
            return
          }
          stop = shown.stop
          live.current = shown
          shown.setRate(startingPace())
          settle('on', 'on')
          return
        } catch (err) {
          if (cancelled) return
          smoothEnded = err instanceof SmoothMissing ? 'missing' : 'failed'
          if (smoothEnded === 'failed') console.warn('smooth motion unavailable, playing without it:', err)
          if (!build) {
            settle('failed', smoothEnded)
            return
          }
        }
      }
      if (!build) return

      const shown = await present(video, canvas, build, (err) => {
        if (cancelled) return
        console.warn('anime4k stopped, playing without it:', err)
        settle('failed', smoothEnded === 'on' ? 'failed' : smoothEnded)
      })
      stop = shown.stop
      if (cancelled) {
        shown.stop()
        return
      }
      settle('on', smoothEnded)
    }

    void start().catch((err) => {
      if (cancelled) return
      console.warn('anime4k unavailable, playing without it:', err)
      settle('failed', smoothEnded === 'on' ? 'failed' : smoothEnded)
    })

    return () => {
      cancelled = true
      gone.abort()
      stop?.()
      stop = undefined
      live.current = null
      setOutcome(undefined)
    }
  }, [video, canvas, place, enabled, mode, tier, generation, source, smoothing, held, letters, retry])

  const missing = smoothing && outcome?.smooth === 'missing'
  useEffect(() => {
    if (!missing) return
    let timer = 0
    let stopped = false
    const check = (wait: number) => {
      timer = window.setTimeout(() => {
        void api
          .get<SmoothFiles>('/api/smooth')
          .then((s) => {
            if (stopped) return
            if (s.ready) setFilesLanded((n) => n + 1)
            else check(s.progress && s.progress.stage !== 'done' && s.progress.stage !== 'failed' ? 3000 : s.canInstall ? 10_000 : 30_000)
          })
          .catch(() => !stopped && check(30_000))
      }, wait)
    }
    check(4000)
    return () => {
      stopped = true
      window.clearTimeout(timer)
    }
  }, [missing])

  const current = outcome && outcome.run.every((dep, i) => Object.is(dep, run[i])) ? outcome : undefined
  const state = <T extends SmoothEnded>(wanted: boolean, ended: T | undefined) => {
    if (!wanted) return 'off'
    if (!webgpuAvailable()) return 'unsupported'
    if (!video || !canvas) return 'off'
    return ended ?? 'starting'
  }
  const upscale = state(enabled, current?.upscale)
  useEffect(() => {
    tellRunning(upscale)
    return () => tellRunning('off')
  }, [upscale])
  return { upscale, smooth: state(smoothing, current?.smooth) }
}

function timeFrames(device: GPUDevice, last: Anime4KPipeline, slow: () => boolean) {
  const pass = last.pass.bind(last)
  let times: number[] = []
  let fired = false
  last.pass = (encoder) => {
    pass(encoder)
    if (fired) return
    const began = performance.now()
    queueMicrotask(() => {
      void device.queue.onSubmittedWorkDone().then(() => {
        times.push(performance.now() - began)
        if (times.length < SLOW_WINDOW) return
        const median = times.toSorted((a, b) => a - b)[times.length >> 1]
        times = []
        if (!fired && median > SLOW_FRAME_MS) fired = slow()
      }, () => {})
    })
  }
}
