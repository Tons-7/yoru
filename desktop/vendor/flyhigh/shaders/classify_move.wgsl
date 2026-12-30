// Where each 8 x 6 tile of one frame is found in the other: the best of 33 x 25 shifts by rgb SAD, both directions
struct Par {
    gw: u32, gh: u32, floor: u32, cut: u32, flash: u32, luma: u32, flip: u32, cells_w: u32,
    taps: u32, step: f32, cell_taps: u32, cell_step: f32, pick: f32, cell_pick: f32, noise: u32, _a: u32,
    region: vec4<u32>, pixels: vec4<u32>,
};
@group(0) @binding(0) var<storage, read_write> stats: array<atomic<u32>, 16>;
@group(0) @binding(1) var<storage, read> cells: array<u32>;
@group(0) @binding(2) var<storage, read_write> tiles: array<u32>;
@group(0) @binding(3) var<uniform> pp: Par;

const H = 54;
const TILES_Y = 9;
const RX = 16;
const RY = 12;
const SPAN = 33;
const SHIFTS = 825;
// levels summed over a tile's 144 samples: a shift's length cost per cell, a changed tile, a tile found nowhere
const LENGTH = 6.0;
const CHANGED = 1152u;
const LOST = 1728u;
const TEXTURED = 400.0;

var<workgroup> best: atomic<u32>;
var<workgroup> still: atomic<u32>;
var<workgroup> skip: u32;

fn cell(layer: i32, x: i32, y: i32) -> vec3<f32> {
    return unpack4x8unorm(cells[(layer * H + y) * i32(pp.cells_w) + x]).rgb * 255.0;
}

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) wg: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    if (lane == 0u) {
        let sum = atomicLoad(&stats[0]);
        skip = u32(sum < pp.cut && (sum < pp.flash || atomicLoad(&stats[2]) < pp.luma));
    }
    if (workgroupUniformLoad(&skip) != 0u) { return; }
    let layer = i32(wg.z);
    let w = i32(pp.cells_w);
    let x0 = i32(wg.x) * 8;
    let y0 = i32(wg.y) * 6;
    for (var s = i32(lane); s < SHIFTS; s += 64) {
        let dx = s % SPAN - RX;
        let dy = s / SPAN - RY;
        if (x0 + dx < 0 || y0 + dy < 0 || x0 + dx + 8 > w || y0 + dy + 6 > H) { continue; }
        var sum = 0.0;
        for (var i = 0; i < 48; i++) {
            let x = x0 + i % 8;
            let y = y0 + i / 8;
            let d = abs(cell(layer, x + dx, y + dy) - cell(1 - layer, x, y));
            sum += d.r + d.g + d.b;
        }
        if (dx == 0 && dy == 0) { atomicStore(&still, u32(sum)); }
        let cost = u32(sum + LENGTH * f32(abs(dx) + abs(dy)));
        atomicMax(&best, ((65535u - cost) << 10u) | u32(SHIFTS - s));
    }
    workgroupBarrier();
    if (lane == 0u) {
        let found = atomicLoad(&best);
        let s = SHIFTS - i32(found & 1023u);
        let dx = s % SPAN - RX;
        let dy = s / SPAN - RY;
        let error = 65535u - (found >> 10u) - u32(LENGTH) * u32(abs(dx) + abs(dy));
        let lost = select(0u, 0x80000000u, error > LOST);
        let changed = select(0u, 0x40000000u, atomicLoad(&still) > CHANGED);
        var mean = vec3<f32>(0.0);
        for (var i = 0; i < 48; i++) { mean += cell(1 - layer, x0 + i % 8, y0 + i / 8); }
        mean /= 48.0;
        var texture = 0.0;
        for (var i = 0; i < 48; i++) {
            let d = abs(cell(1 - layer, x0 + i % 8, y0 + i / 8) - mean);
            texture += d.r + d.g + d.b;
        }
        let textured = select(0u, 0x20000000u, texture > TEXTURED);
        tiles[(layer * TILES_Y + i32(wg.y)) * (w / 8) + i32(wg.x)] =
            lost | changed | textured | u32((dy + RY) * 64 + dx + RX);
    }
}
