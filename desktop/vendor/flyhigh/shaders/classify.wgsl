// Pair classification (stream/classify.rs): rgb difference over a grid, and the strongest coherent brightness change
// The grid runs along the frame's long side first (`flip`: a portrait frame, read transposed); its cells are square.
struct Par {
    gw: u32, gh: u32, floor: u32, cut: u32, flash: u32, luma: u32, flip: u32, cells_w: u32,
    taps: u32, step: f32, cell_taps: u32, cell_step: f32, pick: f32, cell_pick: f32, noise: u32, _a: u32,
    region: vec4<u32>, pixels: vec4<u32>,
};
@group(0) @binding(0) var tex_a: texture_2d<f32>;
@group(0) @binding(1) var tex_b: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<storage, read_write> stats: array<atomic<u32>, 16>;
@group(0) @binding(4) var<uniform> pp: Par;

var<workgroup> luma_change: array<f32, 72>;

// `taps` x `taps` samples `step` texels apart around `p` (0..1 along the long side, then the short), or one as `pick`
fn area(t: texture_2d<f32>, p: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(t));
    let uv = select(p, p.yx, pp.flip != 0u);
    if (pp.pick < 0.0) {
        return textureLoad(t, vec2<i32>(uv * size), 0).rgb;
    }
    if (pp.pick > 0.0) {
        let x = uv * size - 0.5;
        let k = floor(x + 0.5);
        return textureSampleLevel(t, samp, (k + 0.5 + pp.pick * sign(x - k)) / size, 0.0).rgb;
    }
    var sum = vec3<f32>(0.0);
    for (var y = 0u; y < pp.taps; y++) {
        for (var x = 0u; x < pp.taps; x++) {
            let o = (vec2<f32>(f32(x), f32(y)) - 0.5 * f32(pp.taps - 1u)) * pp.step / size;
            sum += textureSampleLevel(t, samp, uv + o, 0.0).rgb;
        }
    }
    return sum / f32(pp.taps * pp.taps);
}

@compute @workgroup_size(8, 9, 1)
fn main(
    @builtin(global_invocation_id) gid: vec3<u32>,
    @builtin(workgroup_id) wg: vec3<u32>,
    @builtin(local_invocation_index) i: u32,
) {
    var luma = 0.0;
    if (gid.x < pp.gw && gid.y < pp.gh) {
        let p = (vec2<f32>(gid.xy) + 0.5) / vec2<f32>(f32(pp.gw), f32(pp.gh));
        let a = area(tex_a, p);
        let b = area(tex_b, p);
        let delta = b - a;
        let d = u32(dot(abs(delta), vec3<f32>(255.0)));
        atomicAdd(&stats[0], d);
        atomicMax(&stats[1], d);
        if (all(gid.xy >= pp.region.xy) && all(gid.xy < pp.region.zw)) {
            atomicAdd(&stats[10], d);
            atomicMax(&stats[11], d);
        }
        luma = dot(delta, vec3<f32>(0.2126, 0.7152, 0.0722));
    }
    luma_change[i] = luma;
    workgroupBarrier();
    if (i == 0u) {
        var one_way = 0.0;
        var total = 0.0;
        for (var j = 0u; j < 72u; j++) {
            let change = luma_change[j];
            one_way += change;
            total += abs(change);
        }
        let cells = min(8u, pp.gw - wg.x * 8u) * min(9u, pp.gh - wg.y * 9u);
        // motion makes a tile both brighter and darker; a flash changes it one way
        if (abs(one_way) >= 0.74 * total) {
            atomicMax(&stats[2], u32(round(abs(one_way) * 255.0 / f32(cells))));
        }
    }
}
