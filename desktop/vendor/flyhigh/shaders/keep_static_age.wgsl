enable f16;
// Static protection, age pass: per pixel, the pairs it stayed unchanged while its surroundings moved
struct P { w: u32, h: u32, wp: u32, hp: u32, thr: f32, min_age: f32, use_mask: u32, _b: u32 };
@group(0) @binding(0) var<storage, read> a: array<f16>;
@group(0) @binding(1) var<storage, read> b: array<f16>;
@group(0) @binding(2) var<storage, read_write> outp: array<f16>;
@group(0) @binding(3) var<uniform> p: P;
// protection mask (option protection_mask): 1 = never interpolate, read as age 255; zeros when use_mask is 0
@group(0) @binding(4) var<storage, read> mask: array<f16>;
@group(0) @binding(5) var<storage, read_write> state: array<f16>;   // [3][hp][wp], then a lock per 8 x 8 tile
@group(0) @binding(6) var<storage, read> near: array<f16>;   // keep_static_near.wgsl
@group(0) @binding(7) var<storage, read> pix: array<f16>;   // keep_static_change.wgsl, 1 = changed
@group(0) @binding(8) var<storage, read_write> own: array<f16>;   // per 8 x 8 tile, its largest age (age_tiles.wgsl)

// state: [0] unchanged pairs, [1] those with change around the pixel (3 x 3 or 8 rays at 4..32 px), [2] the run
const R: i32 = 1;
const DIRS = array<vec2<i32>, 8>(vec2<i32>(1, 0), vec2<i32>(-1, 0), vec2<i32>(0, 1), vec2<i32>(0, -1),
                                 vec2<i32>(1, 1), vec2<i32>(-1, 1), vec2<i32>(1, -1), vec2<i32>(-1, -1));
const FAR = array<i32, 4>(4, 8, 16, 32);
const VERIFIED: f32 = 2.0;
// a pixel flat in both frames is no evidence of standing still
const FLAT: f32 = 0.03;
// the run goes out negated where unprotected: the still test only trusts several unchanged pairs
fn decide(o: u32, plane: u32, still: bool, moved: bool, same: bool) -> f16 {
    let raw = select(0.0, min(f32(state[o]) + 1.0, 255.0), still);
    let seen = select(0.0, min(f32(state[plane + o]) + select(0.0, 1.0, moved), 255.0), still);
    let run = select(0.0, min(f32(state[2u * plane + o]) + 1.0, 255.0), same);
    state[o] = f16(raw);
    state[plane + o] = f16(seen);
    state[2u * plane + o] = f16(run);
    return f16(select(-run, raw, seen >= VERIFIED));
}

// a screen-locked tile (a HUD): TILE_MIN pixels unchanged in this pair that stood while the picture moved for two pairs
// or more gain a step of lock, fewer lose LOCK_DROP; keep_static_lock.wgsl reads the locks
const TILE_MIN: u32 = 12u;
const LOCK_MAX: f32 = 7.0;
const LOCK_DROP: f32 = 2.0;
var<workgroup> standing: atomic<u32>;
var<workgroup> amax: atomic<u32>;
fn lock_tile(tile: u32, planes: u32) {
    let at = planes * p.hp * p.wp + tile;
    let l = f32(state[at]);
    state[at] = f16(select(max(l - LOCK_DROP, 0.0), min(l + 1.0, LOCK_MAX), atomicLoad(&standing) >= TILE_MIN));
}
fn spread(x: u32, y: u32, plane: u32) -> f32 {
    let o = y * p.wp + x;
    var m = 0.0;
    for (var dy = -1; dy <= 1; dy++) { for (var dx = -1; dx <= 1; dx++) {
        let xx = u32(clamp(i32(x) + dx, 0, i32(p.w) - 1)); let yy = u32(clamp(i32(y) + dy, 0, i32(p.h) - 1));
        let q = yy * p.wp + xx;
        for (var c = 0u; c < 3u; c++) {
            m = max(m, abs(f32(a[c * plane + q]) - f32(a[c * plane + o])));
            m = max(m, abs(f32(b[c * plane + q]) - f32(b[c * plane + o])));
        }
    } }
    return m;
}

fn changed(x: u32, y: u32) -> bool {
    return f32(pix[y * p.w + x]) > 0.5;
}

// a workgroup is one 8 x 8 tile
@compute @workgroup_size(8, 8, 1)
fn age(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(workgroup_id) wid: vec3<u32>,
       @builtin(local_invocation_index) li: u32) {
    if (li == 0u) {
        atomicStore(&standing, 0u);
        atomicStore(&amax, 0u);
    }
    workgroupBarrier();
    if (gid.x < p.w && gid.y < p.h) { age_pixel(gid); }
    workgroupBarrier();
    if (li == 0u) {
        let tile = wid.y * ((p.wp + 7u) / 8u) + wid.x;
        lock_tile(tile, 3u);
        own[tile] = f16(f32(i32(atomicLoad(&amax))) - 256.0);
    }
}

fn age_pixel(gid: vec3<u32>) {
    let plane = p.hp * p.wp;
    let o = gid.y * p.wp + gid.x;
    let same = !changed(gid.x, gid.y);
    var still = false;
    if (same) { still = spread(gid.x, gid.y, plane) >= FLAT; }
    var moved = false;
    if (still && f32(near[(gid.y / 8u) * ((p.w + 7u) / 8u) + gid.x / 8u]) > 0.0) {
        for (var k = 0; k < 9 && !moved; k++) {
            let xx = u32(clamp(i32(gid.x) + k % 3 - 1, 0, i32(p.w) - 1)); let yy = u32(clamp(i32(gid.y) + k / 3 - 1, 0, i32(p.h) - 1));
            moved = changed(xx, yy);
        }
        for (var k = 0; k < 32 && !moved; k++) {
            let q = vec2<i32>(i32(gid.x), i32(gid.y)) + DIRS[k / 4] * FAR[k % 4];
            let xx = u32(clamp(q.x, 0, i32(p.w) - 1)); let yy = u32(clamp(q.y, 0, i32(p.h) - 1));
            moved = changed(xx, yy);
        }
    }
    let aged = decide(o, plane, still, moved, same);
    let final_age = select(aged, f16(255.0), p.use_mask != 0u && f32(mask[o]) > 0.5);
    outp[o] = final_age;
    // ages are whole numbers in [-255, 255]
    atomicMax(&amax, u32(i32(f32(final_age)) + 256));
    if (f32(state[o]) >= 1.0 && f32(state[plane + o]) >= 2.0) { atomicAdd(&standing, 1u); }
}
