enable f16;
// GMHS fit step 1: partial normal equations of a robust (Huber-like) affine fit a0 + a1 x + a2 y per E8 flow channel.
// A thread keeps the 36 sums of all four channels and the workgroup sums four at a time: 9 tree reductions, not 36.
// Each sum adds in the order it did one at a time, so the partials are the same.
struct Par { h: u32, w: u32, nwg: u32, use_w: u32, delta: f32, _a: u32, _b: u32, _c: u32 };
@group(0) @binding(0) var<storage, read> flow: array<f16>;
@group(0) @binding(1) var<storage, read> coef: array<f32>;        // [4][4]: a0, a1, a2, pad per channel
@group(0) @binding(2) var<storage, read_write> part: array<f32>;  // [nwg][4][9]
@group(0) @binding(3) var<uniform> pp: Par;

// few elements: WebGPU zeroes workgroup memory first, and Firefox's D3D12 path does that one element at a time in
// code the driver takes about 0.3 ms per element to compile
var<workgroup> sh: array<vec4<f32>, 256>;

fn weight(c: u32, f: f32, x: f32, y: f32) -> f32 {
    if (pp.use_w == 0u) { return 1.0; }
    let r = abs(f - (coef[c * 4u] + coef[c * 4u + 1u] * x + coef[c * 4u + 2u] * y));
    return pp.delta / max(pp.delta, r);
}

fn add(s: ptr<function, array<f32, 9>>, f: f32, x: f32, y: f32, w2: f32) {
    (*s)[0] = (*s)[0] + w2; (*s)[1] = (*s)[1] + w2 * x; (*s)[2] = (*s)[2] + w2 * y;
    (*s)[3] = (*s)[3] + w2 * x * x; (*s)[4] = (*s)[4] + w2 * x * y; (*s)[5] = (*s)[5] + w2 * y * y;
    (*s)[6] = (*s)[6] + w2 * f; (*s)[7] = (*s)[7] + w2 * x * f; (*s)[8] = (*s)[8] + w2 * y * f;
}

// the workgroup's sum of v, on every thread
fn tree(tid: u32, v: vec4<f32>) -> vec4<f32> {
    sh[tid] = v;
    workgroupBarrier();
    for (var off: u32 = 128u; off > 0u; off = off >> 1u) {
        if (tid < off) { sh[tid] = sh[tid] + sh[tid + off]; }
        workgroupBarrier();
    }
    let r = sh[0];
    workgroupBarrier();
    return r;
}

fn put(at: u32, v: vec4<f32>) {
    part[at] = v.x; part[at + 1u] = v.y; part[at + 2u] = v.z; part[at + 3u] = v.w;
}

@compute @workgroup_size(256, 1, 1)
fn main(@builtin(local_invocation_id) lid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>) {
    let n = pp.h * pp.w; let tid = lid.x; let stride = 256u * pp.nwg;
    let sx = 2.0 / f32(max(pp.w - 1u, 1u)); let sy = 2.0 / f32(max(pp.h - 1u, 1u));
    var s0: array<f32, 9>; var s1: array<f32, 9>; var s2: array<f32, 9>; var s3: array<f32, 9>;
    var i: u32 = wid.x * 256u + tid;
    loop {
        if (i >= n) { break; }
        let yy = i / pp.w; let xx = i - yy * pp.w;
        let x = -1.0 + sx * f32(xx); let y = -1.0 + sy * f32(yy);
        let f0 = f32(flow[i]); let f1 = f32(flow[n + i]); let f2 = f32(flow[2u * n + i]); let f3 = f32(flow[3u * n + i]);
        add(&s0, f0, x, y, weight(0u, f0, x, y));
        add(&s1, f1, x, y, weight(1u, f1, x, y));
        add(&s2, f2, x, y, weight(2u, f2, x, y));
        add(&s3, f3, x, y, weight(3u, f3, x, y));
        i = i + stride;
    }
    let at = wid.x * 36u;
    let a0 = tree(tid, vec4<f32>(s0[0], s0[1], s0[2], s0[3]));
    let b0 = tree(tid, vec4<f32>(s0[4], s0[5], s0[6], s0[7]));
    let a1 = tree(tid, vec4<f32>(s1[0], s1[1], s1[2], s1[3]));
    let b1 = tree(tid, vec4<f32>(s1[4], s1[5], s1[6], s1[7]));
    let a2 = tree(tid, vec4<f32>(s2[0], s2[1], s2[2], s2[3]));
    let b2 = tree(tid, vec4<f32>(s2[4], s2[5], s2[6], s2[7]));
    let a3 = tree(tid, vec4<f32>(s3[0], s3[1], s3[2], s3[3]));
    let b3 = tree(tid, vec4<f32>(s3[4], s3[5], s3[6], s3[7]));
    let last = tree(tid, vec4<f32>(s0[8], s1[8], s2[8], s3[8]));
    if (tid == 0u) {
        put(at, a0); put(at + 4u, b0); part[at + 8u] = last.x;
        put(at + 9u, a1); put(at + 13u, b1); part[at + 17u] = last.y;
        put(at + 18u, a2); put(at + 22u, b2); part[at + 26u] = last.z;
        put(at + 27u, a3); put(at + 31u, b3); part[at + 35u] = last.w;
    }
}
