enable f16;
// Static protection, the HUD around a screen-locked tile (keep_static_age*.wgsl count them): a pixel unchanged this pair
// within REACH tiles of one is held at once, the digit a counter has just lit too, which has no history of its own
struct P { w: u32, h: u32, wp: u32, hp: u32, thr: f32, min_age: f32, use_mask: u32, planes: u32 };
@group(0) @binding(0) var<storage, read> state: array<f16>;   // [planes][hp][wp], then a lock per 8 x 8 tile
@group(0) @binding(1) var<storage, read_write> ages: array<f16>;
@group(0) @binding(2) var<uniform> p: P;
@group(0) @binding(3) var<storage, read_write> own: array<f16>;   // per tile, its largest age
// the fast path (2 planes): keep_static_age_tex.wgsl's bits of the ages reaching min_age, here those raised to it
@group(0) @binding(4) var<storage, read_write> old: array<atomic<u32>>;

const LOCK: f32 = 4.0;
const REACH: i32 = 3;

// per tile of the workgroup's four
var<workgroup> near_lock: array<atomic<u32>, 4>;

// a workgroup is four 8 x 8 tiles side by side, a thread four pixels of a row; its threads look at the
// (2 REACH + 1)^2 tiles around each of the four
@compute @workgroup_size(64, 1, 1)
fn main(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_index) li: u32) {
    if (li < 4u) { atomicStore(&near_lock[li], 0u); }
    workgroupBarrier();
    let side = u32(2 * REACH + 1);
    let tw = (p.wp + 7u) / 8u;
    let th = (p.hp + 7u) / 8u;
    let base = p.planes * p.hp * p.wp;
    for (var e = li; e < 4u * side * side; e += 64u) {
        let k = e / (side * side); let q = e % (side * side);
        let t = vec2<i32>(i32(wid.x * 4u + k), i32(wid.y)) + vec2<i32>(i32(q % side), i32(q / side)) - vec2<i32>(REACH);
        if (all(t >= vec2<i32>(0)) && t.x < i32(tw) && t.y < i32(th)
            && f32(state[base + u32(t.y) * tw + u32(t.x)]) >= LOCK) {
            atomicOr(&near_lock[k], 1u);
        }
    }
    workgroupBarrier();
    let tx = wid.x * 4u + li;
    if (li < 4u && tx < tw && atomicLoad(&near_lock[li]) != 0u) {
        let tile = wid.y * tw + tx;
        own[tile] = max(own[tile], f16(p.min_age));
    }
    let y = wid.y * 8u + li / 8u; let x0 = wid.x * 32u + (li % 8u) * 4u;
    if (y >= p.hp || atomicLoad(&near_lock[(li % 8u) / 2u]) == 0u) { return; }
    for (var j = 0u; j < 4u; j++) {
        if (x0 + j < p.wp) {
            let o = y * p.wp + x0 + j;
            // the fast path packs 256 x the verified pairs above the unchanged ones
            let both = f32(state[o]);
            if (both - floor(both / 256.0) * 256.0 >= 1.0) {
                ages[o] = max(ages[o], f16(p.min_age));
                let x = x0 + j;
                if (p.planes == 2u && x < p.w) { atomicOr(&old[y * ((p.wp + 31u) / 32u) + x / 32u], 1u << (x % 32u)); }
            }
        }
    }
}
