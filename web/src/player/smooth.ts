import { useSyncExternalStore } from 'react'
import type { Anime4KPipeline } from 'anime4k-webgpu'
import type { FhEngine, FhModel, FhPacer, FhStream } from './flyhigh_web'
import { api, fetchAuthed } from '../lib/api'
import { readKey, writeKey } from '../lib/storage'
import { audioDelayed, delayAudio, followOutput } from './audioDelay'
import { keepLetters } from './letters'
import { nearestVideoRate } from './rates'

type Lib = typeof import('./flyhigh_web')

export interface SmoothFiles {
  ready: boolean
  version: string
  wanted: string
  canInstall: boolean
  progress?: { stage: string; bytes: number; total: number; error?: string }
}

export class SmoothMissing extends Error {}

export type DeviceSmooth = 'auto' | 'off' | 'on'
const DEVICE_KEY = 'yoru.smooth'
const KERNELS_KEY = 'yoru.smooth.kernels'

const COMPILE_AHEAD_MS = 3000
const REMEMBERED_KERNELS = 300

function rememberedKernels(): string[] {
  try {
    const names: unknown = JSON.parse(readKey(KERNELS_KEY) ?? '[]')
    return Array.isArray(names) ? names.filter((n): n is string => typeof n === 'string') : []
  } catch {
    return []
  }
}

function compiledKernels(engine: FhEngine): string[] {
  try {
    return engine.compiledKernels()
  } catch {
    return []
  }
}

const badKernels = new Set<string>()
const aheadNames = new WeakMap<FhEngine, Set<string>>()
const aheadKept = new WeakMap<FhEngine, unknown[]>()
const aheadJob = new WeakMap<FhEngine, Promise<void>>()

function sourceOf(engine: FhEngine, name: string): { code: string; entry: string } | null {
  try {
    return engine.kernelSource(name) as { code: string; entry: string } | null
  } catch {
    return null
  }
}

async function compileAhead(engine: FhEngine, device: GPUDevice) {
  const have = new Set(compiledKernels(engine))
  const done = aheadNames.get(engine) ?? new Set<string>()
  aheadNames.set(engine, done)
  const kept = aheadKept.get(engine) ?? []
  aheadKept.set(engine, kept)
  const jobs: Promise<unknown>[] = []
  for (const name of rememberedKernels()) {
    if (have.has(name) || done.has(name) || badKernels.has(name)) continue
    done.add(name)
    const source = sourceOf(engine, name)
    if (!source) {
      badKernels.add(name)
      continue
    }
    device.pushErrorScope('validation')
    const module = device.createShaderModule({ code: source.code })
    const invalid = device.popErrorScope().then((err) => {
      if (err) badKernels.add(name)
    })
    const job = device
      .createComputePipelineAsync({ layout: 'auto', compute: { module, entryPoint: source.entry } })
      .then((pipeline) => kept.push(pipeline))
      .catch(() => badKernels.add(name))
    jobs.push(invalid, job)
  }
  if (jobs.length) await Promise.race([Promise.allSettled(jobs), new Promise((r) => setTimeout(r, COMPILE_AHEAD_MS))])
}

function compiledAhead(engine: FhEngine, device: GPUDevice): Promise<void> {
  const job = (aheadJob.get(engine) ?? Promise.resolve()).then(() => compileAhead(engine, device))
  aheadJob.set(engine, job)
  return job
}

const releaseAhead = (engine: FhEngine) => aheadKept.get(engine)?.splice(0)

export function prepareSmooth() {
  if (!('gpu' in navigator)) return
  void smoothEngine()
    .then(({ engine, device }) => compiledAhead(engine, device))
    .catch(() => {})
}

export function smoothDevice(): Promise<GPUDevice | null> {
  if (!('gpu' in navigator)) return Promise.resolve(null)
  return smoothEngine()
    .then(({ device }) => device)
    .catch(() => null)
}

function rememberKernels(engine: FhEngine) {
  const names = new Set([...compiledKernels(engine), ...rememberedKernels()])
  for (const bad of badKernels) names.delete(bad)
  writeKey(KERNELS_KEY, JSON.stringify([...names].slice(0, REMEMBERED_KERNELS)))
}

export function deviceSmooth(): DeviceSmooth {
  const v = readKey(DEVICE_KEY)
  return v === 'on' || v === 'off' ? v : 'auto'
}
export const setDeviceSmooth = (choice: DeviceSmooth) => writeKey(DEVICE_KEY, choice === 'auto' ? null : choice)

export const touchDevice = () => typeof matchMedia === 'function' && matchMedia('(hover: none) and (pointer: coarse)').matches

export const noWebGPU = () => (window.isSecureContext ? 'This browser has no WebGPU.' : "Needs Yoru's secure address (HTTPS).")

export function smoothHere(choice: DeviceSmooth, shared: boolean): boolean {
  if (choice === 'off') return false
  if (choice === 'on') return true
  return shared && !touchDevice()
}

export type SmoothRate = 'auto' | 'high' | 'mid' | 'low'
export const SMOOTH_RATES: readonly SmoothRate[] = ['auto', 'high', 'mid', 'low']
export const asSmoothRate = (v: string | undefined): SmoothRate =>
  SMOOTH_RATES.includes(v as SmoothRate) ? (v as SmoothRate) : 'auto'
export const RATE_NAMES: Record<SmoothRate, string> = { auto: 'Auto', high: 'Highest', mid: 'Middle', low: 'Lowest' }

const HIGHEST_FPS = 120
const ANIME_FPS = 24000 / 1001
const MAX_FACTOR = 8
const LOWEST_TIMES = 1.9
const FIT = 0.002

type PaceMode = { factor: number } | { target: number }
interface Pace {
  mode: PaceMode
  fps: number
}

const sameMode = (a: PaceMode, b: PaceMode): boolean =>
  'factor' in a ? 'factor' in b && a.factor === b.factor : 'target' in b && a.target === b.target

function pacesFor(screenHz: number, sourceHz: number): Pace[] {
  const source = sourceHz || ANIME_FPS
  const out: Pace[] = []
  if (!screenHz) {
    for (let n = MAX_FACTOR; n >= 2; n--) if (n * source <= HIGHEST_FPS + 0.5) out.push({ mode: { factor: n }, fps: n * source })
    return out
  }
  for (let k = 1; screenHz / k >= source * LOWEST_TIMES; k++) {
    const fps = screenHz / k
    if (fps > HIGHEST_FPS + 0.5) continue
    const n = Math.round(fps / source)
    const fits = n >= 2 && Math.abs(n * source * k - screenHz) <= screenHz * FIT
    if (fits && n > MAX_FACTOR) continue
    out.push(fits ? { mode: { factor: n }, fps: n * source } : { mode: { target: fps }, fps })
  }
  return out.length ? out : [{ mode: { factor: 1 }, fps: source }]
}

function ratePace(rate: SmoothRate, screenHz: number, sourceHz: number, stepsDown = 0): Pace {
  const paces = pacesFor(screenHz, sourceHz)
  if (rate === 'auto') return paces[Math.min(paces.length - 1, stepsDown)]
  if (rate === 'high') return paces[0]
  if (rate === 'low') return paces[paces.length - 1]
  return paces[Math.floor(paces.length / 2)]
}

export function rateFps(rate: SmoothRate, screenHz: number, sourceHz: number): number {
  return ratePace(rate, screenHz, sourceHz).fps
}

export function timesEpisode(fps: number, sourceHz: number): number {
  return Math.round((fps / (sourceHz || ANIME_FPS)) * 10) / 10
}

function knownValue() {
  let value = 0
  const watchers = new Set<() => void>()
  return {
    get: () => value,
    tell: (next: number) => {
      if (next === value) return
      value = next
      for (const watcher of watchers) watcher()
    },
    subscribe: (watcher: () => void) => {
      watchers.add(watcher)
      return () => watchers.delete(watcher)
    },
  }
}
const knownScreen = knownValue()
const knownSource = knownValue()
const knownRunning = knownValue()
const lastScreenHz = knownScreen.get
export const useKnownScreenHz = (): number => useSyncExternalStore(knownScreen.subscribe, knownScreen.get)
export const useKnownSourceHz = (): number => useSyncExternalStore(knownSource.subscribe, knownSource.get)
export const useRunningFps = (): number => useSyncExternalStore(knownRunning.subscribe, knownRunning.get)

export function rateLabel(rate: SmoothRate, screenHz: number, sourceHz: number, runningFps = 0): string {
  return `${runningFps || Math.round(rateFps(rate, screenHz, sourceHz))} fps`
}

const canvasOwners = new WeakMap<HTMLCanvasElement, object>()
export function claimCanvas(canvas: HTMLCanvasElement): object {
  const token = {}
  canvasOwners.set(canvas, token)
  canvasRedraws.delete(canvas)
  return token
}

const canvasRedraws = new WeakMap<HTMLCanvasElement, () => void>()
export const setCanvasRedraw = (canvas: HTMLCanvasElement, redraw: () => void) => canvasRedraws.set(canvas, redraw)
export const redrawCanvas = (canvas: HTMLCanvasElement) => canvasRedraws.get(canvas)?.()
export const ownsCanvas = (canvas: HTMLCanvasElement, token: object) => canvasOwners.get(canvas) === token

export interface SmoothLive {
  shown: number
  screenHz: number
}
const live = new WeakMap<HTMLVideoElement, SmoothLive>()
export const smoothLive = (video: HTMLVideoElement): SmoothLive | undefined => live.get(video)

export type SmoothState = 'off' | 'starting' | 'on' | 'unsupported' | 'failed' | 'missing'

interface Engine {
  engine: FhEngine
  model: FhModel
  device: GPUDevice
}

let loading: Promise<Engine> | null = null
let broken: { err: unknown; at: number } | null = null
const RETRY_BROKEN_MS = 10 * 60_000
const lostListeners = new Set<() => void>()

export const forgetSmoothFailure = () => {
  broken = null
}

function smoothEngine(): Promise<Engine> {
  if (broken && Date.now() - broken.at < RETRY_BROKEN_MS) return Promise.reject(broken.err)
  broken = null
  loading ??= load().catch((err) => {
    loading = null
    throw err
  })
  return loading
}

const file = async (name: string) => {
  const res = await fetchAuthed(`/api/smooth/${name}`)
  if (!res.ok) throw new Error(`${name}: ${res.status}`)
  return res
}

let libLoading: Promise<Lib> | null = null

function engineLib(): Promise<Lib> {
  libLoading ??= file('flyhigh_web.js')
    .then((r) => r.text())
    .then(async (code) => {
      const url = URL.createObjectURL(new Blob([code], { type: 'text/javascript' }))
      try {
        const lib = (await import(/* @vite-ignore */ url)) as Lib
        await lib.default({ module_or_path: file('flyhigh_web_bg.wasm') })
        return lib
      } finally {
        URL.revokeObjectURL(url)
      }
    })
    .catch((err) => {
      libLoading = null
      throw err
    })
  return libLoading
}

async function load(): Promise<Engine> {
  const status = await api.get<SmoothFiles>('/api/smooth')
  if (!status.ready) throw new SmoothMissing('smooth motion is not installed on the PC')
  const [lib, graph, manifest, weights] = await Promise.all([
    engineLib(),
    file('graph.json').then((r) => r.text()),
    file('flyhighfg.json').then((r) => r.text()),
    file('flyhighfg.weights').then((r) => r.arrayBuffer()),
  ])
  let engine: FhEngine
  let device: GPUDevice | undefined
  let model: FhModel
  try {
    engine = await lib.FhEngine.create({})
    device = engine.device() as GPUDevice
    model = engine.loadModel(graph, manifest, new Uint8Array(weights))
  } catch (err) {
    device?.destroy()
    broken = { err, at: Date.now() }
    throw err
  }
  loaded = device
  void device.lost.then(() => {
    loading = null
    if (loaded === device) loaded = null
    for (const listener of lostListeners) listener()
  })
  return { engine, model, device }
}

let loaded: GPUDevice | null = null

export const loadedSmoothDevice = (): GPUDevice | null => loaded

export function recording(device: GPUDevice) {
  const made: Array<GPUTexture | GPUBuffer> = []
  const proxy = new Proxy(device, {
    get(target, prop) {
      if (prop === 'createTexture') {
        return (d: GPUTextureDescriptor) => {
          const t = target.createTexture(d)
          made.push(t)
          return t
        }
      }
      if (prop === 'createBuffer') {
        return (d: GPUBufferDescriptor) => {
          const b = target.createBuffer(d)
          made.push(b)
          return b
        }
      }
      const v = Reflect.get(target, prop, target)
      return typeof v === 'function' ? v.bind(target) : v
    },
  })
  return { device: proxy, release: () => made.splice(0).forEach((r) => r.destroy()) }
}

const BLIT = /* wgsl */ `
struct V { @builtin(position) p: vec4f, @location(0) uv: vec2f }
@vertex fn vs(@builtin(vertex_index) i: u32) -> V {
  var pos = array<vec2f, 3>(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
  var o: V;
  o.p = vec4f(pos[i], 0, 1);
  o.uv = vec2f(pos[i].x * 0.5 + 0.5, 0.5 - pos[i].y * 0.5);
  return o;
}
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@fragment fn fs(i: V) -> @location(0) vec4f { return vec4f(textureSampleLevel(t, s, i.uv, 0).rgb, 1); }`

const BLIT_VIDEO = BLIT.replace('texture_2d<f32>', 'texture_external').replace(
  'textureSampleLevel(t, s, i.uv, 0)',
  'textureSampleBaseClampToEdge(t, s, i.uv)',
)

const DELAY_KEPT_MS = 1500
const dropping = new WeakMap<HTMLMediaElement, ReturnType<typeof setTimeout>>()

function keepDelay(video: HTMLMediaElement) {
  const soon = dropping.get(video)
  if (soon === undefined) return
  clearTimeout(soon)
  dropping.delete(video)
}

function dropDelaySoon(video: HTMLMediaElement) {
  keepDelay(video)
  dropping.set(
    video,
    setTimeout(() => {
      dropping.delete(video)
      void delayAudio(video, 0).catch(() => {})
    }, DELAY_KEPT_MS),
  )
}

const delaying = new WeakMap<HTMLMediaElement, number>()

function holdDelay(video: HTMLMediaElement): () => void {
  keepDelay(video)
  delaying.set(video, (delaying.get(video) ?? 0) + 1)
  let held = true
  return () => {
    if (!held) return
    held = false
    const left = (delaying.get(video) ?? 1) - 1
    delaying.set(video, left)
    if (left === 0) dropDelaySoon(video)
  }
}

const blitPipeline = (device: GPUDevice, module: GPUShaderModule, format: GPUTextureFormat) =>
  device.createRenderPipeline({
    layout: 'auto',
    vertex: { module, entryPoint: 'vs' },
    fragment: { module, entryPoint: 'fs', targets: [{ format }] },
    primitive: { topology: 'triangle-list' },
  })

export function videoCopier(device: GPUDevice, video: HTMLVideoElement, into: GPUTexture): () => void {
  let copyWorks = true
  let pipeline: GPURenderPipeline | undefined
  let sampler: GPUSampler | undefined
  return () => {
    if (copyWorks) {
      try {
        device.queue.copyExternalImageToTexture({ source: video }, { texture: into }, [into.width, into.height])
        return
      } catch (err) {
        if (!(err instanceof TypeError)) throw err
        copyWorks = false
      }
    }
    pipeline ??= blitPipeline(device, device.createShaderModule({ code: BLIT_VIDEO }), into.format)
    sampler ??= device.createSampler({ magFilter: 'linear', minFilter: 'linear' })
    const encoder = device.createCommandEncoder()
    const pass = encoder.beginRenderPass({
      colorAttachments: [{ view: into.createView(), loadOp: 'clear', storeOp: 'store' }],
    })
    pass.setPipeline(pipeline)
    pass.setBindGroup(
      0,
      device.createBindGroup({
        layout: pipeline.getBindGroupLayout(0),
        entries: [
          { binding: 0, resource: device.importExternalTexture({ source: video }) },
          { binding: 1, resource: sampler },
        ],
      }),
    )
    pass.draw(3)
    pass.end()
    device.queue.submit([encoder.finish()])
  }
}

const INPUTS = 16
const OUTPUTS = 12
const MAX_OUTPUTS = 24
const OUTPUT_HOLD_MS = 250
const HISTORY = 8
const MAX_QUEUED = 3

type Classified = { kind: string; motion: number }
const OFFSET_SAMPLES = 48
const SLOW_WINDOWS = 3
const SLOW_WINDOW_MS = 2000
const SLOW_DROPS_PER_SECOND = 5
const SLOW_LAG_MS = 220
const SLOW_LOST = 2
const MAX_SKIPPED = 4
const MIN_OWED = 20
const STARVED_SHARE = 0.6
const MIN_SOURCE_FPS = 12
const CRAWL_FPS = 10
const SAMPLE_EVERY = 30
const SAMPLE_RETRIES = 8
const RECOVER_WINDOWS = 15
const PRECISE_ABOVE = 1280
const PLAIN_PAIR_SHARE = 0.6
const PRECISE_RETRY_MS = 5 * 60_000
const PRECISE_RETRY_MOST_MS = 2 * 60 * 60_000
const VIDEO_FRAMES = 3
const SOURCE_FRAMES = 16
const REST_AFTER_MS = 500

const preciseSlow = new Map<string, { at: number; wait: number }>()

function preciseSlowFor(key: string, slow = false): boolean {
  const was = preciseSlow.get(key)
  if (slow) {
    preciseSlow.set(key, { at: Date.now(), wait: was ? Math.min(was.wait * 2, PRECISE_RETRY_MOST_MS) : PRECISE_RETRY_MS })
  }
  const now = preciseSlow.get(key)
  return !!now && Date.now() - now.at < now.wait
}

type Frame = { source: number } | { output: number }
interface Request {
  id: number
  previous: number
  current: number
  t: number
  due_ms: number
  probe?: boolean
}

export async function presentSmooth({
  video,
  canvas,
  held,
  letters,
  rate,
  build,
  signal,
  onSlow,
  onLost,
}: {
  video: HTMLVideoElement
  canvas: HTMLCanvasElement
  held: boolean
  letters: boolean
  rate: SmoothRate
  build?: (device: GPUDevice, input: GPUTexture, shared: boolean) => Anime4KPipeline[]
  signal: AbortSignal
  onSlow: () => void
  onLost: () => void
}) {
  const { engine, model, device } = await smoothEngine()
  const lib = await engineLib()
  signal.throwIfAborted()
  const context = canvas.getContext('webgpu')
  if (!context) throw new Error('no WebGPU canvas context')

  const letDelayGo = holdDelay(video)
  const run = { stopped: false }
  const undo: Array<() => void> = []
  const release = () => {
    for (const step of undo.splice(0).toReversed()) {
      try {
        step()
      } catch (err) {
        console.debug('smooth motion: released after its device', err)
      }
    }
  }
  const lost = () => {
    if (!run.stopped) {
      run.stopped = true
      release()
      letDelayGo()
    }
    onLost()
  }
  lostListeners.add(lost)
  undo.push(() => lostListeners.delete(lost))

  try {
    return await start({
      lib, engine, model, device, context, video, canvas, held, letters, rate, build, signal, onSlow, run, undo, release, letDelayGo,
    })
  } catch (err) {
    run.stopped = true
    release()
    letDelayGo()
    throw err
  }
}

async function start({
  lib,
  engine,
  model,
  device,
  context,
  video,
  canvas,
  held,
  letters,
  rate,
  build,
  signal,
  onSlow,
  run,
  undo,
  release,
  letDelayGo,
}: {
  lib: Lib
  engine: FhEngine
  model: FhModel
  device: GPUDevice
  context: GPUCanvasContext
  video: HTMLVideoElement
  canvas: HTMLCanvasElement
  held: boolean
  letters: boolean
  rate: SmoothRate
  build?: (device: GPUDevice, input: GPUTexture, shared: boolean) => Anime4KPipeline[]
  signal: AbortSignal
  onSlow: () => void
  run: { stopped: boolean }
  undo: Array<() => void>
  release: () => void
  letDelayGo: () => void
}) {
  knownSource.tell(0)
  const view = canvas.ownerDocument.defaultView ?? window
  const shift = view.performance.timeOrigin - performance.timeOrigin
  const native = { width: video.videoWidth, height: video.videoHeight }
  let upscaleInput: GPUTexture | undefined
  let pipelines: Anime4KPipeline[] = []
  let size = native
  if (build) {
    const upscaling = recording(device)
    undo.push(upscaling.release)
    upscaleInput = upscaling.device.createTexture({
      size: [native.width, native.height, 1],
      format: 'rgba16float',
      usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
    })
    pipelines = build(upscaling.device, upscaleInput, true)
    const out = pipelines[pipelines.length - 1].getOutputTexture()
    size = { width: out.width, height: out.height }
  }
  canvas.setAttribute('width', String(size.width))
  canvas.setAttribute('height', String(size.height))

  undo.push(() => releaseAhead(engine))
  await compiledAhead(engine, device)
  signal.throwIfAborted()
  if (run.stopped) throw new Error('stopped while starting')
  const preciseKey = (setting: SmoothRate) => `${setting}|${held ? 'held' : 'plain'}|${build ? 'up' : 'native'}|${size.height}`
  let precise = Math.max(size.width, size.height) > PRECISE_ABOVE && !preciseSlowFor(preciseKey(rate))
  const open = (): FhStream =>
    engine.stream(
      model,
      { width: size.width, height: size.height, preciseMotion: precise, preciseIterations: 2, nearestSource: true },
      { mode: 'video', cadence: held, held_frames: { mean: 0.0033, max: 0.06 }, inputs: INPUTS, outputs: OUTPUTS },
    )
  let stream = open()
  undo.push(() => stream.free())
  const base: { mode: PaceMode; lookahead: boolean; fps_limit: number; pair_cost_seed_ms?: number; mid_cost_seed_ms?: number } = {
    mode: ratePace(rate, lastScreenHz(), 0).mode,
    lookahead: true,
    fps_limit: HIGHEST_FPS,
  }
  const pacer: FhPacer = new lib.FhPacer({ ...base, playback_rate: video.playbackRate })
  undo.push(() => pacer.free())

  const format = navigator.gpu.getPreferredCanvasFormat()
  context.configure({ device, format, alphaMode: 'opaque' })
  const token = claimCanvas(canvas)
  canvas.dataset.precise = precise ? '1' : '0'
  undo.push(() => {
    if (!ownsCanvas(canvas, token)) return
    canvasRedraws.delete(canvas)
    context.unconfigure()
  })

  const keeping = recording(device)
  undo.push(keeping.release)
  const keeper = letters ? keepLetters(keeping.device, size, format) : undefined
  canvas.dataset.letters = keeper ? '1' : '0'

  const sampler = device.createSampler({ magFilter: 'linear', minFilter: 'linear' })
  const blitModule = device.createShaderModule({ code: BLIT })
  const pipelineFor = (module: GPUShaderModule, target: GPUTextureFormat) => blitPipeline(device, module, target)
  const toScreen = pipelineFor(blitModule, format)
  const toSlot = pipelineFor(blitModule, 'rgba8unorm')
  let fromVideo: GPURenderPipeline | undefined

  const draw = (encoder: GPUCommandEncoder, pipeline: GPURenderPipeline, group: GPUBindGroup, view: GPUTextureView) => {
    const pass = encoder.beginRenderPass({
      colorAttachments: [{ view, loadOp: 'clear', clearValue: { r: 0, g: 0, b: 0, a: 1 }, storeOp: 'store' }],
    })
    pass.setPipeline(pipeline)
    pass.setBindGroup(0, group)
    pass.draw(3)
    pass.end()
  }
  const groupFor = (pipeline: GPURenderPipeline, texture: GPUTexture) =>
    device.createBindGroup({
      layout: pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: texture.createView() },
        { binding: 1, resource: sampler },
      ],
    })

  const slotViews = new Map<number, GPUTextureView>()
  const slotView = (slot: number) => {
    let view = slotViews.get(slot)
    if (!view) {
      view = (stream.inputTexture(slot) as GPUTexture).createView()
      slotViews.set(slot, view)
    }
    return view
  }
  const upscaled = build ? groupFor(toSlot, pipelines[pipelines.length - 1].getOutputTexture()) : undefined

  let copyWorks = true
  const copyVideo = upscaleInput && videoCopier(device, video, upscaleInput)
  const write = (slot: number) => {
    draft(slot, keeper ? keeper.own(slot).createView() : slotView(slot))
    if (!keeper) return
    const encoder = device.createCommandEncoder()
    keeper.lift(encoder, written, slot, slotView(slot))
    device.queue.submit([encoder.finish()])
  }
  const draft = (slot: number, into: GPUTextureView) => {
    if (copyVideo && upscaled) {
      if (video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) copyVideo()
      const encoder = device.createCommandEncoder()
      for (const p of pipelines) p.pass(encoder)
      draw(encoder, toSlot, upscaled, into)
      device.queue.submit([encoder.finish()])
      return
    }
    if (copyWorks) {
      try {
        if (keeper) {
          const whole = [size.width, size.height]
          device.queue.copyExternalImageToTexture({ source: video }, { texture: keeper.own(slot) }, whole)
        } else {
          stream.pushVideo(slot, video)
        }
        return
      } catch (err) {
        if (!(err instanceof TypeError)) throw err
        copyWorks = false
      }
    }
    fromVideo ??= pipelineFor(device.createShaderModule({ code: BLIT_VIDEO }), 'rgba8unorm')
    const group = device.createBindGroup({
      layout: fromVideo.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: device.importExternalTexture({ source: video }) },
        { binding: 1, resource: sampler },
      ],
    })
    const encoder = device.createCommandEncoder()
    draw(encoder, fromVideo, group, into)
    device.queue.submit([encoder.finish()])
  }

  const outBetween = new Map<number, Request>()
  const shownGroups = new Map<string, GPUBindGroup>()
  let lastShown: Frame | undefined
  setCanvasRedraw(canvas, () => {
    if (lastShown) present(lastShown)
  })
  const present = (frame: Frame) => {
    lastShown = frame
    const source = 'source' in frame
    const slot = source ? frame.source : frame.output
    const key = `${source ? 'i' : 'o'}${slot}`
    let group = shownGroups.get(key)
    if (!group) {
      const own = source ? (keeper?.own(slot) ?? stream.inputTexture(slot)) : stream.outputTexture(slot)
      group = groupFor(toScreen, own as GPUTexture)
      shownGroups.set(key, group)
    }
    const encoder = device.createCommandEncoder()
    const screen = context.getCurrentTexture().createView()
    draw(encoder, toScreen, group, screen)
    const between = source ? undefined : outBetween.get(slot)
    if (keeper && between) keeper.put(encoder, between.previous, between.current, screen)
    device.queue.submit([encoder.finish()])
  }

  let pending = 0
  let poking = false
  const poke = () => {
    if (pending <= 0 || run.stopped) {
      poking = false
      return
    }
    try {
      device.queue.submit([])
    } catch {
      poking = false
      return
    }
    view.setTimeout(poke, 1)
  }
  const nudge = <T>(promise: Promise<T>): Promise<T> => {
    pending++
    if (!poking) {
      poking = true
      view.setTimeout(poke, 8)
    }
    return promise.finally(() => pending--)
  }

  const costSampler = () => {
    let left = 0
    let misses = 0
    let measured = false
    return {
      due: () => {
        if (left > 0) {
          left--
          return false
        }
        left = SAMPLE_EVERY - 1
        return true
      },
      landed: (ok: boolean, untimed = false) => {
        if (ok) measured = true
        misses = ok ? 0 : misses + 1
        if (!ok && (misses <= SAMPLE_RETRIES || (untimed && measured))) left = 0
      },
    }
  }
  const pairs = costSampler()
  const mids = costSampler()
  const cost = (stage: 'pair' | 'mid', ms: Promise<number | null> | undefined) => {
    const from = stage === 'pair' ? pairs : mids
    if (!ms) {
      from.landed(false)
      return
    }
    nudge(ms)
      .then((v) => {
        if (run.stopped) return
        from.landed(v !== null && pacer.costSample(performance.now(), stage, v), v === null)
      })
      .catch(() => from.landed(false))
  }

  const pts = new Map<number, number>()
  const outPts = new Map<number, number>()
  const outputFreeAt = Array.from({ length: OUTPUTS }, () => 0)
  const takeOutput = (now: number, due: number) => {
    let out = outputFreeAt.findIndex((t) => t <= now)
    if (out < 0) {
      if (outputFreeAt.length < MAX_OUTPUTS) {
        out = stream.addOutput()
        outputFreeAt[out] = 0
      } else {
        out = outputFreeAt.indexOf(Math.min(...outputFreeAt))
      }
    }
    outputFreeAt[out] = Math.max(now, due) + OUTPUT_HOLD_MS
    return out
  }
  let statsPending = false
  let waiting: Request[] = []
  let pushedSince = 0
  const generate = (now: number, requests: Request[]) => {
    if (statsPending) {
      waiting.push(...requests)
      return
    }
    for (const r of requests) {
      if (pushedSince < VIDEO_FRAMES) {
        pacer.skipped(r.id)
        continue
      }
      const out = takeOutput(now, r.due_ms)
      let written = false
      try {
        if (r.probe || mids.due()) {
          const g = stream.generateTimed(r.t, out) as { written: boolean; cost?: Promise<number | null> }
          cost('mid', g.cost)
          written = g.written
        } else {
          written = stream.generate(r.t, out)
        }
      } catch (err) {
        console.warn('smooth motion: a frame was not generated', err)
      }
      if (!written) {
        outputFreeAt[out] = 0
        pacer.skipped(r.id)
        continue
      }
      pacer.generated(now, r.id, out)
      outBetween.set(out, r)
      const a = pts.get(r.previous)
      const b = pts.get(r.current)
      if (a !== undefined && b !== undefined) outPts.set(out, a + (b - a) * r.t)
      else outPts.delete(out)
    }
  }

  keepDelay(video)
  const offsets: number[] = []
  let delayed = Math.round(audioDelayed(video))
  let lag = 0
  let audioFollows = true
  const followAudio = (frame: Frame) => {
    if (video.paused || video.seeking) return
    const shown = 'source' in frame ? pts.get(frame.source) : outPts.get(frame.output)
    if (shown === undefined) return
    offsets.push((video.currentTime * 1000 - shown) / (video.playbackRate || 1))
    if (offsets.length < OFFSET_SAMPLES) return
    const median = offsets.toSorted((x, y) => x - y)[offsets.length >> 1]
    offsets.length = 0
    lag = median
    if (!audioFollows) return
    const want = Math.round(Math.min(300, Math.max(0, median)))
    if (Math.abs(want - delayed) < 15) return followOutput(video)
    delayed = want
    delayAudio(video, want)
      .then((ok) => {
        if (!ok) delayed = 0
      })
      .catch(() => {
        audioFollows = false
      })
  }

  let epoch = 0
  let prev = -1
  const recent: number[] = []
  const queued: number[] = []
  let written = -1
  let lastMedia = -1
  let lostFrames = 0
  let chain = Promise.resolve()
  let handle = 0
  let dropPrecise = false
  let stale = true
  const withoutPrecise = () => {
    dropPrecise = false
    const next = open()
    const old = stream
    stream = next
    setTimeout(() => {
      try {
        old.free()
      } catch (err) {
        console.debug('smooth motion: released after its device', err)
      }
    }, 2000)
    slotViews.clear()
    shownGroups.clear()
    outputFreeAt.length = OUTPUTS
    canvas.dataset.precise = '0'
    restart()
    reseed(PLAIN_PAIR_SHARE)
    stream.warmUp()
  }
  const onFrame = (_now: number, meta: VideoFrameCallbackMetadata) => {
    if (run.stopped) return
    handle = video.requestVideoFrameCallback(onFrame)
    wake()
    if (lastMedia >= 0 && video.playbackRate <= 1) {
      const skipped = Math.round((meta.mediaTime - lastMedia) * (sourceHz || ANIME_FPS)) - 1
      if (skipped > 0 && skipped <= MAX_SKIPPED) lostFrames += skipped
    }
    lastMedia = meta.mediaTime
    if (dropPrecise) {
      try {
        withoutPrecise()
      } catch (err) {
        if (!run.stopped) console.warn('smooth motion: precise motion was not dropped', err)
      }
    }
    if (queued.length >= MAX_QUEUED) {
      lostFrames++
      return
    }
    const now = performance.now()
    const at = meta.mediaTime * 1000
    let slot: number
    let early: Promise<Classified> | undefined
    let after = -1
    try {
      after = written
      slot = stream.nextInput([...recent, ...queued])
      if (slot < 0) return
      write(slot)
      if (stale) {
        stale = false
        present({ source: slot })
      }
      early = after >= 0 ? nudge(stream.classify(after, slot) as Promise<Classified>) : undefined
    } catch (err) {
      if (!run.stopped) console.warn('smooth motion: a frame was skipped', err)
      return
    }
    early?.catch(() => {})
    pts.set(slot, at)
    queued.push(slot)
    const mine = epoch
    written = slot
    chain = chain
      .then(() => pushFrame(slot, at, now, mine, after, early))
      .finally(() => queued.splice(queued.indexOf(slot), 1))
  }
  const pushFrame = async (slot: number, at: number, now: number, mine: number, after: number, early?: Promise<Classified>) => {
    if (run.stopped || mine !== epoch) return
    try {
      let kind = 'motion'
      let motion: number | undefined
      if (prev >= 0) {
        const c = await (early && after === prev ? early : nudge(stream.classify(prev, slot) as Promise<Classified>))
        if (run.stopped || mine !== epoch) return
        kind = c.kind
        motion = c.motion
      }
      generate(now, pacer.sourceFrame(now, { id: slot, ptsMs: at, kind, motion }) as Request[])
      let p: { statsPending?: boolean; cost?: Promise<number | null> }
      if (pairs.due()) {
        p = stream.pushTimed(slot, at)
        cost('pair', p.cost)
      } else {
        p = stream.push(slot, at)
      }
      pushedSince++
      prev = slot
      recent.push(slot)
      while (recent.length > HISTORY) recent.shift()
      if (p.statsPending) statsPending = true
      const pushedAt = performance.now()
      generate(pushedAt, pacer.pairReady(pushedAt) as Request[])
      if (p.statsPending) {
        let landed = false
        try {
          await nudge(stream.stats())
          landed = true
        } finally {
          statsPending = false
          const held = waiting
          waiting = []
          if (!run.stopped && landed && mine === epoch) generate(performance.now(), held)
          else if (!run.stopped) for (const r of held) pacer.skipped(r.id)
        }
      }
    } catch (err) {
      if (!run.stopped) console.warn('smooth motion: a frame was skipped', err)
    }
  }

  let raf = 0
  let last = 0
  let resting = false
  let quietSince = 0
  let windowStart = 0
  let lastCounts: Record<string, number> | null = null
  let slowWindows = 0
  let slowFired = false
  const counts = () => (pacer.report() as { counters?: Record<string, number> }).counters ?? {}
  let screenHz = 0
  let sourceHz = 0
  let rawSource = 0
  let checkedAt = 0
  let shownCount = 0
  let shownSince = 0
  let pace = rate
  let stepsDown = 0
  let cleanWindows = 0
  const applyPace = (now: number) => {
    const next = ratePace(pace, screenHz, sourceHz, stepsDown)
    const fps = Math.round(next.fps)
    canvas.dataset.target = String(fps)
    if (ownsCanvas(canvas, token)) knownRunning.tell(fps)
    if (sameMode(next.mode, base.mode)) return
    base.mode = next.mode
    pacer.setOptions(now, { ...base, playback_rate: video.playbackRate })
  }
  const settleScreen = (now: number) => {
    if (now - checkedAt < (screenHz ? 2000 : 250)) return
    checkedAt = now
    const r = pacer.report() as {
      display_ready?: boolean
      display?: { display_hz?: number }
      source_ready?: boolean
      source_hz?: number
    }
    const told = r.display_ready ? (r.display?.display_hz ?? 0) : 0
    const hz = told > 0 && Math.abs(told - screenHz) > told * 0.005 ? Math.round(told * 100) / 100 : screenHz
    const raw =
      r.source_ready && pushedSince >= SOURCE_FRAMES && (r.source_hz ?? 0) >= MIN_SOURCE_FPS ? (r.source_hz ?? 0) : 0
    const steady = raw > 0 && rawSource > 0 && Math.abs(raw - rawSource) / raw < 0.03
    rawSource = raw
    const fps = (raw ? nearestVideoRate(raw) || (steady ? Math.round(raw * 1000) / 1000 : 0) : 0) || sourceHz
    if (hz === screenHz && fps === sourceHz) return
    screenHz = hz
    sourceHz = fps
    knownScreen.tell(screenHz)
    if (sourceHz) knownSource.tell(sourceHz)
    applyPace(now)
  }
  const countShown = (now: number) => {
    if (!shownSince) shownSince = now
    if (now - shownSince < 1000) return
    const shown = Math.round((shownCount * 1000) / (now - shownSince))
    shownCount = 0
    shownSince = now
    live.set(video, { shown, screenHz })
    canvas.dataset.shown = String(shown)
  }
  undo.push(() => {
    if (!ownsCanvas(canvas, token)) return
    live.delete(video)
    knownRunning.tell(0)
    knownSource.tell(0)
    delete canvas.dataset.shown
    delete canvas.dataset.target
    delete canvas.dataset.precise
    delete canvas.dataset.letters
  })
  const quiet = (now: number, busy: boolean) => {
    const playing = !video.paused && video.readyState > HTMLMediaElement.HAVE_CURRENT_DATA
    if (busy || playing || video.seeking || queued.length > 0 || statsPending || waiting.length > 0) {
      quietSince = 0
      return false
    }
    if (!quietSince) quietSince = now
    return now - quietSince >= REST_AFTER_MS
  }
  const rest = () => {
    view.cancelAnimationFrame(raf)
    resting = true
    shownCount = 0
    shownSince = 0
    if (!ownsCanvas(canvas, token)) return
    live.set(video, { shown: 0, screenHz })
    canvas.dataset.shown = '0'
  }
  const wake = () => {
    if (run.stopped || !resting) return
    resting = false
    quietSince = 0
    last = 0
    windowStart = 0
    lastCounts = null
    raf = view.requestAnimationFrame(onTick)
  }
  const onTick = (stamp: number) => {
    if (run.stopped) return
    raf = view.requestAnimationFrame(onTick)
    const now = stamp + shift
    if (last && now - last > 50) pacer.hostStall(now, now - last)
    last = now
    settleScreen(now)
    const tick = pacer.tick(now) as { present?: { frame: Frame }; generate: Request[] }
    if (tick.present) {
      present(tick.present.frame)
      if ('output' in tick.present.frame) outputFreeAt[tick.present.frame.output] = 0
      followAudio(tick.present.frame)
      shownCount++
    }
    countShown(now)
    generate(now, tick.generate)
    if (quiet(now, !!tick.present || tick.generate.length > 0)) return rest()

    if (!windowStart) windowStart = now
    if (now - windowStart < SLOW_WINDOW_MS || slowFired) return
    const counted = counts()
    const before = lastCounts
    lastCounts = counted
    const seconds = (now - windowStart) / 1000
    windowStart = now
    const missed = lostFrames
    lostFrames = 0
    if (video.paused || !before) return
    const delta = (key: string) => (counted[key] ?? 0) - (before[key] ?? 0)
    const charged = delta('drops') - delta('drops_stall_exempt') - delta('drops_settle_exempt') + delta('pairs_skipped_gpu')
    const sources = delta('sources')
    const arrival = sources / seconds
    const output = 'factor' in base.mode ? Math.min(base.mode.factor * arrival, HIGHEST_FPS) : base.mode.target
    const moving = sources > 0 ? (sources - delta('holds') - delta('cuts')) / sources : 0
    const owed = Math.max(0, output - arrival) * seconds * moving
    const starved = owed >= MIN_OWED && delta('presented_mids') < owed * STARVED_SHARE
    const crawling = counted.ticks !== undefined && seconds < (2 * SLOW_WINDOW_MS) / 1000 && delta('ticks') / seconds < CRAWL_FPS
    const struggling =
      charged / seconds > SLOW_DROPS_PER_SECOND || lag > SLOW_LAG_MS || starved || crawling || missed >= SLOW_LOST

    slowWindows = struggling ? slowWindows + 1 : 0
    cleanWindows = struggling ? 0 : cleanWindows + 1
    if (stepsDown > 0 && cleanWindows >= RECOVER_WINDOWS) {
      stepsDown--
      cleanWindows = 0
      lastCounts = null
      applyPace(now)
      return
    }
    if (slowWindows < SLOW_WINDOWS) return
    slowWindows = 0
    if (precise) {
      precise = false
      preciseSlowFor(preciseKey(pace), true)
      dropPrecise = true
      lastCounts = null
      return
    }
    const current = ratePace(pace, screenHz, sourceHz, stepsDown)
    if (pace === 'auto' && ratePace(pace, screenHz, sourceHz, stepsDown + 1).fps < current.fps) {
      stepsDown++
      lastCounts = null
      applyPace(now)
      return
    }
    slowFired = true
    onSlow()
  }

  const restart = () => {
    epoch++
    waiting = []
    pacer.reset(performance.now())
    stream.reset()
    prev = -1
    written = -1
    lastMedia = -1
    lostFrames = 0
    pushedSince = 0
    recent.length = 0
    pts.clear()
    outPts.clear()
    outBetween.clear()
    outputFreeAt.fill(0)
    offsets.length = 0
    lastCounts = null
    lag = 0
  }
  const speed = () => pacer.setOptions(performance.now(), { ...base, playback_rate: video.playbackRate })
  const reseed = (pairShare: number) => {
    const now = performance.now()
    const known = pacer.report() as { pair_cost_ms?: number; mid_cost_ms?: number }
    const usable = (ms: number | undefined): ms is number => typeof ms === 'number' && Number.isFinite(ms) && ms > 0
    if (usable(known.pair_cost_ms)) base.pair_cost_seed_ms = known.pair_cost_ms * pairShare
    if (usable(known.mid_cost_ms)) base.mid_cost_seed_ms = known.mid_cost_ms
    pacer.setOptions(now, { ...base, playback_rate: video.playbackRate })
    pacer.modeChange(now)
  }
  const resettle = () => reseed(1)
  const onSeeking = () => {
    stale = true
  }
  video.addEventListener('seeking', onSeeking)
  video.addEventListener('seeking', restart)
  video.addEventListener('seeking', wake)
  video.addEventListener('play', wake)
  video.addEventListener('ratechange', speed)
  document.addEventListener('fullscreenchange', resettle)
  undo.push(() => {
    video.removeEventListener('seeking', onSeeking)
    video.removeEventListener('seeking', restart)
    video.removeEventListener('seeking', wake)
    video.removeEventListener('play', wake)
    video.removeEventListener('ratechange', speed)
    document.removeEventListener('fullscreenchange', resettle)
  })

  stream.warmUp()
  await device.queue.onSubmittedWorkDone()
  releaseAhead(engine)
  rememberKernels(engine)
  undo.push(() => rememberKernels(engine))
  signal.throwIfAborted()
  if (run.stopped) throw new Error('stopped while starting')

  if (video.paused && !video.seeking && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) {
    try {
      const slot = stream.nextInput([])
      if (slot >= 0) {
        write(slot)
        present({ source: slot })
      }
    } catch (err) {
      console.warn('smooth motion: the paused picture was not drawn', err)
    }
  }
  handle = video.requestVideoFrameCallback(onFrame)
  raf = view.requestAnimationFrame(onTick)
  undo.push(() => {
    video.cancelVideoFrameCallback(handle)
    if (!view.closed) view.cancelAnimationFrame(raf)
  })

  return {
    stop: () => {
      if (run.stopped) return
      run.stopped = true
      release()
      letDelayGo()
    },
    setRate: (next: SmoothRate) => {
      if (run.stopped || next === pace) return
      pace = next
      stepsDown = 0
      cleanWindows = 0
      applyPace(performance.now())
    },
  }
}
