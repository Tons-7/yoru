// Counts of tiles found nowhere in the other frame and of changed tiles moving unlike every neighbour, all and textured
struct Par {
    gw: u32, gh: u32, floor: u32, cut: u32, flash: u32, luma: u32, flip: u32, cells_w: u32,
    taps: u32, step: f32, cell_taps: u32, cell_step: f32, pick: f32, cell_pick: f32, noise: u32, _a: u32,
    region: vec4<u32>, pixels: vec4<u32>,
};
@group(0) @binding(0) var<storage, read_write> stats: array<atomic<u32>, 16>;
@group(0) @binding(1) var<storage, read> tiles: array<u32>;
@group(0) @binding(2) var<uniform> pp: Par;

const TILES_Y = 9;

fn shift(t: u32) -> vec2<i32> {
    return vec2<i32>(i32(t & 63u), i32((t >> 6u) & 63u));
}

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let sum = atomicLoad(&stats[0]);
    if (sum < pp.cut && (sum < pp.flash || atomicLoad(&stats[2]) < pp.luma)) { return; }
    let tiles_x = i32(pp.cells_w / 8u);
    let plane = tiles_x * TILES_Y;
    let i = i32(gid.x);
    if (i >= 2 * plane) { return; }
    let layer = i / plane;
    let x = i % tiles_x;
    let y = (i % plane) / tiles_x;
    let t = tiles[i];
    let has_texture = (t >> 29u) & 1u;
    let lost = t >> 31u;
    if (lost != 0u) { atomicAdd(&stats[3], 1u); }
    if (has_texture != 0u) { atomicAdd(&stats[7], 1u); }
    if ((lost & has_texture) != 0u) { atomicAdd(&stats[8], 1u); }
    if ((t & 0x40000000u) == 0u) { return; }
    var alone = true;
    for (var n = 0; n < 4; n++) {
        let p = vec2<i32>(x, y) + vec2<i32>(i32(n == 0) - i32(n == 1), i32(n == 2) - i32(n == 3));
        if (p.x < 0 || p.y < 0 || p.x >= tiles_x || p.y >= TILES_Y) { continue; }
        let d = abs(shift(tiles[(layer * TILES_Y + p.y) * tiles_x + p.x]) - shift(t));
        if (d.x <= 2 && d.y <= 2) { alone = false; }
    }
    if (alone) {
        atomicAdd(&stats[4], 1u);
        if (has_texture != 0u) { atomicAdd(&stats[9], 1u); }
    }
}
