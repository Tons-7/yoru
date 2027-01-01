const CODE = /* wgsl */ `
@group(0) @binding(0) var one: texture_2d<f32>;
@group(0) @binding(1) var two: texture_2d<f32>;
@group(0) @binding(2) var three: texture_2d<f32>;
@group(0) @binding(3) var even: sampler;

const EDGE = 100.0 / 255.0;
const SAME = 24.5 / 255.0;
const CLOSE = 64.5 / 255.0;
const ALIKE = 32.5 / 255.0;
const STEP = 1.0 / 255.0;
const OLD = 2.5 / 255.0;
const DENSE = 0.15;
const CELL = 16;

struct Corner {
  @builtin(position) at: vec4f,
  @location(0) uv: vec2f,
}

@vertex fn cover(@builtin(vertex_index) id: u32) -> Corner {
  let uv = vec2f(f32((id << 1) & 2), f32(id & 2));
  return Corner(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

fn light(color: vec4f) -> f32 {
  return dot(color.rgb, vec3f(0.2126, 0.7152, 0.0722));
}

fn inside(at: vec2i, size: vec2i) -> bool {
  return all(at >= vec2i(0)) && all(at < size);
}

@fragment fn shrink(corner: Corner) -> @location(0) vec4f {
  let wide = vec2f(dpdx(corner.uv.x), dpdy(corner.uv.y));
  let first = corner.uv - wide / 2.0;
  let count = vec2i(clamp(ceil(wide * vec2f(textureDimensions(one)) / 2.0 - 0.01), vec2f(1.0), vec2f(8.0)));
  var sum = vec3f(0.0);
  for (var y = 0; y < count.y; y++) {
    for (var x = 0; x < count.x; x++) {
      let part = (vec2f(f32(x), f32(y)) + 0.5) / vec2f(count);
      sum += textureSampleLevel(one, even, first + part * wide, 0.0).rgb;
    }
  }
  return vec4f(sum / f32(count.x * count.y), 1.0);
}

@fragment fn blank(corner: Corner) -> @location(0) vec4f {
  return vec4f(0.0);
}

@fragment fn copy(corner: Corner) -> @location(0) vec4f {
  return textureLoad(one, vec2i(corner.at.xy), 0);
}

@fragment fn look(corner: Corner) -> @location(0) vec4f {
  let at = vec2i(corner.at.xy);
  let size = vec2i(textureDimensions(one));
  let a = light(textureLoad(one, at, 0));
  let b = light(textureLoad(two, at, 0));
  let past = textureLoad(three, at, 0);
  let same = abs(a - b) <= SAME;
  var around = array<vec2i, 4>(vec2i(-2, 0), vec2i(2, 0), vec2i(0, -2), vec2i(0, 2));
  var found = false;
  for (var i = 0; i < 4; i++) {
    let next = at + around[i];
    if (!inside(next, size)) {
      continue;
    }
    let p = light(textureLoad(one, next, 0));
    let q = light(textureLoad(two, next, 0));
    let s = p - a;
    let t = q - b;
    found = found || (same && abs(p - q) <= SAME && abs(s) > EDGE && abs(t) > EDGE && s * t > 0.0);
  }
  let had = select(0.0, 1.0, past.g > 0.5);
  let held = select(0.0, max(past.r - STEP, 0.0), same && past.g > 0.5);
  let age = select(held, min(past.r + STEP, 1.0), found);
  return vec4f(age, had, select(had, 0.0, same), select(0.0, 1.0, same));
}

@fragment fn count(corner: Corner) -> @location(0) vec4f {
  let first = vec2i(corner.at.xy) * CELL;
  let size = vec2i(textureDimensions(one));
  var sum = vec3f(0.0);
  for (var y = 0; y < CELL; y++) {
    for (var x = 0; x < CELL; x++) {
      let at = first + vec2i(x, y);
      if (!inside(at, size)) {
        continue;
      }
      let seen = textureLoad(one, at, 0);
      sum += vec3f(select(0.0, 1.0, seen.r > OLD), seen.g, seen.b);
    }
  }
  return vec4f(sum / f32(CELL * CELL), 1.0);
}

@fragment fn keep(corner: Corner) -> @location(0) vec4f {
  let at = vec2i(corner.at.xy);
  let size = vec2i(textureDimensions(one));
  let grid = vec2i(textureDimensions(two));
  let cell = at / CELL;
  let seen = textureLoad(one, at, 0);
  if (seen.a < 0.5) {
    return vec4f(0.0);
  }
  var seeds = 0.0;
  var had = 0.0;
  var lost = 0.0;
  for (var y = -1; y <= 1; y++) {
    for (var x = -4; x <= 4; x++) {
      let next = cell + vec2i(x, y);
      if (!inside(next, grid)) {
        continue;
      }
      let held = textureLoad(two, next, 0);
      had += held.g;
      lost += held.b;
      seeds += select(0.0, held.r, y == 0 && abs(x) <= 1);
    }
  }
  if (had > 0.0 && lost * 4.0 > had) {
    return vec4f(seen.r, 0.0, seen.g, 1.0);
  }
  var kept = seen.r > OLD && seeds / 3.0 > DENSE;
  if (!kept && seen.g > 0.5) {
    for (var v = -3; v <= 3; v++) {
      for (var u = -3; u <= 3; u++) {
        let next = at + vec2i(u, v);
        if (inside(next, size)) {
          kept = kept || textureLoad(one, next, 0).r > 0.0;
        }
      }
    }
  }
  return vec4f(seen.r, select(0.0, 1.0, kept), seen.g, 1.0);
}

@fragment fn spread(corner: Corner) -> @location(0) vec4f {
  let at = vec2i(corner.at.xy);
  let size = vec2i(textureDimensions(one));
  var near = false;
  var wide = false;
  var hole = false;
  for (var y = -3; y <= 3; y++) {
    for (var x = -3; x <= 3; x++) {
      let next = at + vec2i(x, y);
      if (!inside(next, size)) {
        continue;
      }
      let kept = textureLoad(three, next, 0);
      if (max(kept.g, kept.b) > 0.5) {
        hole = hole || kept.g > 0.5;
        wide = true;
        near = near || (abs(x) <= 2 && abs(y) <= 2);
      }
    }
  }
  let off = abs(light(textureLoad(one, at, 0)) - light(textureLoad(two, at, 0)));
  let back = (near && off <= CLOSE) || (wide && off <= ALIKE);
  return vec4f(select(0.0, 1.0, back), select(0.0, 1.0, hole), 0.0, 1.0);
}

@fragment fn cut(corner: Corner) -> @location(0) vec4f {
  let at = vec2i(corner.at.xy);
  return vec4f(textureLoad(one, at, 0).rgb, 1.0) * select(1.0, 0.0, textureLoad(two, at, 0).g > 0.5);
}

@fragment fn halve(corner: Corner) -> @location(0) vec4f {
  let first = vec2i(corner.at.xy) * 2;
  let size = vec2i(textureDimensions(one));
  var sum = vec4f(0.0);
  for (var y = 0; y < 2; y++) {
    for (var x = 0; x < 2; x++) {
      let at = first + vec2i(x, y);
      if (inside(at, size)) {
        sum += textureLoad(one, at, 0);
      }
    }
  }
  return sum / max(sum.a, 1.0);
}

@fragment fn heal(corner: Corner) -> @location(0) vec4f {
  let own = textureLoad(one, vec2i(corner.at.xy), 0);
  return own + textureSampleLevel(two, even, corner.uv, 0.0) * (1.0 - saturate(own.a));
}

@fragment fn lift(corner: Corner) -> @location(0) vec4f {
  let own = textureLoad(one, vec2i(corner.at.xy), 0);
  let hole = saturate(textureSampleLevel(three, even, corner.uv, 0.0).g * 2.0);
  let healed = textureSampleLevel(two, even, corner.uv, 0.0);
  let filled = mix(own.rgb, healed.rgb / max(healed.a, 0.01), hole);
  return vec4f(select(own.rgb, filled, healed.a > 0.01), 1.0);
}

@fragment fn put(corner: Corner) -> @location(0) vec4f {
  let at = vec2i(corner.at.xy);
  let back = textureSampleLevel(three, even, corner.uv, 0.0).r;
  if (back < 0.004) {
    discard;
  }
  return vec4f((textureLoad(one, at, 0).rgb + textureLoad(two, at, 0).rgb) / 2.0, back);
}`

type Step = 'shrink' | 'blank' | 'copy' | 'look' | 'count' | 'keep' | 'spread' | 'cut' | 'halve' | 'heal' | 'lift' | 'put'

interface Size {
  width: number
  height: number
}

interface Sheet {
  texture: GPUTexture
  view: GPUTextureView
  format: GPUTextureFormat
}

interface Leaf {
  own: Sheet
  small: Sheet
  ages: Sheet
  mask: Sheet
  before: number
}

export interface Letters {
  own: (slot: number) => GPUTexture
  lift: (encoder: GPUCommandEncoder, before: number, slot: number, into: GPUTextureView) => void
  put: (encoder: GPUCommandEncoder, from: number, to: number, target: GPUTextureView) => void
}

const TALL = 600
const LINES = 480
const CELL = 16
const LEVELS = 5
const SAMPLED = new Set<Step>(['shrink', 'heal', 'lift', 'put'])
const PLAIN: GPUTextureFormat = 'rgba8unorm'
const DEEP: GPUTextureFormat = 'rgba16float'

export function keepLetters(device: GPUDevice, size: Size, screen: GPUTextureFormat): Letters {
  const small = size.height <= TALL ? size : { width: Math.ceil((size.width * LINES) / size.height), height: LINES }
  const sheet = (of: Size, format = PLAIN): Sheet => {
    const usage =
      GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_DST | GPUTextureUsage.COPY_SRC
    const texture = device.createTexture({ size: [of.width, of.height, 1], format, usage })
    return { texture, view: texture.createView(), format }
  }
  const halves = [small]
  while (halves.length <= LEVELS) {
    const last = halves[halves.length - 1]
    halves.push({ width: Math.ceil(last.width / 2), height: Math.ceil(last.height / 2) })
  }
  const leaves = new Map<number, Leaf>()
  const leafOf = (slot: number) => {
    let leaf = leaves.get(slot)
    if (!leaf) {
      leaf = { own: sheet(size), small: sheet(small), ages: sheet(small), mask: sheet(small), before: -1 }
      leaves.set(slot, leaf)
    }
    return leaf
  }
  const seen = sheet(small)
  const cells = sheet({ width: Math.ceil(small.width / CELL), height: Math.ceil(small.height / CELL) }, DEEP)
  const down = halves.map((of) => sheet(of, DEEP))
  const up = halves.slice(0, LEVELS).map((of) => sheet(of, DEEP))

  const module = device.createShaderModule({ code: CODE })
  const sampler = device.createSampler({ magFilter: 'linear', minFilter: 'linear' })
  const pipes = new Map<string, GPURenderPipeline>()
  const pipeFor = (step: Step, format: GPUTextureFormat) => {
    const key = `${step} ${format}`
    let pipe = pipes.get(key)
    if (!pipe) {
      const blend: GPUBlendState | undefined =
        step === 'put'
          ? {
              color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha' },
              alpha: { srcFactor: 'zero', dstFactor: 'one' },
            }
          : undefined
      pipe = device.createRenderPipeline({
        layout: 'auto',
        vertex: { module, entryPoint: 'cover' },
        fragment: { module, entryPoint: step, targets: [{ format, blend }] },
      })
      pipes.set(key, pipe)
    }
    return pipe
  }
  const pass = (
    encoder: GPUCommandEncoder,
    step: Step,
    given: GPUTextureView[],
    view: GPUTextureView,
    format: GPUTextureFormat,
  ) => {
    const pipe = pipeFor(step, format)
    const entries: GPUBindGroupEntry[] = given.map((resource, binding) => ({ binding, resource }))
    if (SAMPLED.has(step)) entries.push({ binding: 3, resource: sampler })
    const drawing = encoder.beginRenderPass({
      colorAttachments: [{ view, loadOp: step === 'put' ? 'load' : 'clear', storeOp: 'store' }],
    })
    drawing.setPipeline(pipe)
    if (entries.length) drawing.setBindGroup(0, device.createBindGroup({ layout: pipe.getBindGroupLayout(0), entries }))
    drawing.draw(3)
    drawing.end()
  }
  const fill = (encoder: GPUCommandEncoder, step: Step, given: Sheet[], into: Sheet) =>
    pass(encoder, step, given.map((from) => from.view), into.view, into.format)

  for (const step of ['shrink', 'blank', 'copy', 'look', 'keep', 'spread', 'lift'] as const) pipeFor(step, PLAIN)
  for (const step of ['count', 'cut', 'halve', 'heal'] as const) pipeFor(step, DEEP)
  pipeFor('put', screen)

  return {
    own: (slot) => leafOf(slot).own.texture,
    lift: (encoder, before, slot, into) => {
      const leaf = leafOf(slot)
      fill(encoder, 'shrink', [leaf.own], leaf.small)
      const last = before === slot ? undefined : leaves.get(before)
      leaf.before = last ? before : -1
      if (!last) {
        fill(encoder, 'blank', [], leaf.ages)
        fill(encoder, 'blank', [], leaf.mask)
        pass(encoder, 'copy', [leaf.own.view], into, PLAIN)
        return
      }
      fill(encoder, 'look', [last.small, leaf.small, last.ages], seen)
      fill(encoder, 'count', [seen], cells)
      fill(encoder, 'keep', [seen, cells], leaf.ages)
      fill(encoder, 'spread', [last.small, leaf.small, leaf.ages], leaf.mask)
      fill(encoder, 'cut', [leaf.small, leaf.mask], down[0])
      for (let at = 1; at < down.length; at++) fill(encoder, 'halve', [down[at - 1]], down[at])
      for (let at = up.length - 1; at >= 0; at--) fill(encoder, 'heal', [down[at], up[at + 1] ?? down[at + 1]], up[at])
      pass(encoder, 'lift', [leaf.own.view, up[0].view, leaf.mask.view], into, PLAIN)
    },
    put: (encoder, from, to, target) => {
      const [a, b] = [leaves.get(from), leaves.get(to)]
      if (a && b?.before === from) pass(encoder, 'put', [a.own.view, b.own.view, b.mask.view], target, screen)
    },
  }
}
