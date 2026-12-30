enable f16;
// Static protection, apply: pixels static >= `min_age` pairs take the sources' mean (two-pair ramp); render in place
struct P { w: u32, h: u32, wp: u32, hp: u32, thr: f32, min_age: f32, use_mask: u32, _b: u32 };
@group(0) @binding(0) var<storage, read> ages: array<f16>;
@group(0) @binding(1) var<storage, read> sa: array<f16>;
@group(0) @binding(2) var<storage, read> sb: array<f16>;
@group(0) @binding(3) var<storage, read_write> render: array<f16>;
@group(0) @binding(4) var<uniform> q: P;

@compute @workgroup_size(8, 8, 1)
fn apply(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= q.w || gid.y >= q.h) { return; }
    let o = gid.y * q.wp + gid.x;
    // age 0 is a pixel that changed in this pair: no share of the mean even at the shortest ramp (frames 1)
    let ag = f32(ages[o]);
    let k = select(0.0, clamp((ag - q.min_age + 2.0) / 2.0, 0.0, 1.0), ag >= 1.0);
    if (k <= 0.0) { return; }
    let plane = q.hp * q.wp;
    for (var c = 0u; c < 3u; c++) {
        let i = c * plane + o;
        render[i] = f16(mix(f32(render[i]), 0.5 * (f32(sa[i]) + f32(sb[i])), k));
    }
}
