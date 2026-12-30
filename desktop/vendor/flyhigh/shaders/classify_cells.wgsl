// A pair's frames averaged on a grid of square cells, 54 across the short side, for classify_move.wgsl, with the
// brightness gained and lost between them
struct Par {
    gw: u32, gh: u32, floor: u32, cut: u32, flash: u32, luma: u32, flip: u32, cells_w: u32,
    taps: u32, step: f32, cell_taps: u32, cell_step: f32, pick: f32, cell_pick: f32, noise: u32, _a: u32,
    region: vec4<u32>, pixels: vec4<u32>,
};
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<storage, read_write> stats: array<atomic<u32>, 16>;
@group(0) @binding(4) var<storage, read_write> cells: array<u32>;
@group(0) @binding(5) var<uniform> pp: Par;

const H = 54u;

// `cell_taps` x `cell_taps` samples `cell_step` texels apart around `p` (long side, then short), or one as `cell_pick`
fn area(t: texture_2d<f32>, p: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(t));
    let uv = select(p, p.yx, pp.flip != 0u);
    if (pp.cell_pick < 0.0) {
        return textureLoad(t, vec2<i32>(uv * size), 0).rgb;
    }
    if (pp.cell_pick > 0.0) {
        let x = uv * size - 0.5;
        let k = floor(x + 0.5);
        return textureSampleLevel(t, samp, (k + 0.5 + pp.cell_pick * sign(x - k)) / size, 0.0).rgb;
    }
    var sum = vec3<f32>(0.0);
    for (var y = 0u; y < pp.cell_taps; y++) {
        for (var x = 0u; x < pp.cell_taps; x++) {
            let o = (vec2<f32>(f32(x), f32(y)) - 0.5 * f32(pp.cell_taps - 1u)) * pp.cell_step / size;
            sum += textureSampleLevel(t, samp, uv + o, 0.0).rgb;
        }
    }
    return sum / f32(pp.cell_taps * pp.cell_taps);
}

@compute @workgroup_size(8, 6, 1)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (atomicLoad(&stats[0]) < pp.floor) { return; }
    let w = pp.cells_w;
    var a = vec3<f32>(0.0);
    var b = vec3<f32>(0.0);
    for (var y = 0u; y < 4u; y++) {
        for (var x = 0u; x < 4u; x++) {
            let p = (vec2<f32>(gid.xy) + (vec2<f32>(f32(x), f32(y)) + 0.5) * 0.25) / vec2<f32>(f32(w), f32(H));
            a += area(tex_a, p);
            b += area(tex_b, p);
        }
    }
    a /= 16.0;
    b /= 16.0;
    let i = gid.y * w + gid.x;
    cells[i] = pack4x8unorm(vec4<f32>(a, 0.0));
    cells[w * H + i] = pack4x8unorm(vec4<f32>(b, 0.0));
    let luma = dot(b - a, vec3<f32>(0.2126, 0.7152, 0.0722)) * 1020.0;
    if (luma > 0.0) { atomicAdd(&stats[5], u32(luma)); } else { atomicAdd(&stats[6], u32(-luma)); }
}
