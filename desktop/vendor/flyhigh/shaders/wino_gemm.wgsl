enable f16;
// Winograd batched GEMM, one batch per transform point xi (workgroup z): M[xi][co][tile] = sum_ci V[xi][ci][tile] *
// U[xi][ci][co]. Unlike the tiled convs nothing is gathered: A and B are plain rows. V comes in the tensor type
// (f16 on the f16 path) and is widened as it goes to workgroup memory: the products and sums are f32. 8 tiles x 4 channels a thread;
// the host derives the 64-tile variant by rewriting the TX line below (gpu/pipeline.rs)
struct P { cinp: u32, n: u32, np: u32, tiles_p: u32, zskip: u32, _a: u32, _b: u32, _c: u32 };
@group(0) @binding(0) var<storage, read> V: array<vec4<f16>>;
@group(0) @binding(1) var<storage, read> U: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> M: array<vec4<f32>>;
@group(0) @binding(3) var<uniform> p: P;
const TX: u32 = 16u; const TY: u32 = 16u;
const TM: u32 = TX * 8u; const TN: u32 = TY * 4u; const KS: u32 = 16u;
const AW: u32 = TM / 4u; const BW: u32 = TN / 4u;
var<workgroup> As: array<vec4<f32>, KS * AW>;
var<workgroup> Bs: array<vec4<f32>, KS * BW>;

fn put(i: u32, co: u32, v: vec4<f32>) {
    if (co < p.n) { M[i] = v; }
}

@compute @workgroup_size(TX * TY)
fn main(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let m0 = wid.y * TM; let n0 = wid.x * TN; let xi = wid.z;
    let tx = lid.x % TX; let ty = lid.x / TX;
    var c00 = vec4<f32>(0.0); var c01 = vec4<f32>(0.0); var c02 = vec4<f32>(0.0); var c03 = vec4<f32>(0.0);
    var c10 = vec4<f32>(0.0); var c11 = vec4<f32>(0.0); var c12 = vec4<f32>(0.0); var c13 = vec4<f32>(0.0);
    let tq = p.tiles_p / 4u; let uq = p.np / 4u;
    let vbase = xi * p.cinp * tq; let ubase = xi * p.cinp * uq;
    // a thread whose four channels are all padding skips its FMAs (cout 36 or 48 in a 64-channel tile)
    let on = n0 + ty * 4u < p.n;
    // p.zskip: 16-channel groups [lo16, hi16) of known zeros; their V rows are never written
    let zt0 = p.zskip & 0xffffu; let zt1 = p.zskip >> 16u;
    for (var kb: u32 = 0u; kb < p.cinp; kb = kb + KS) {
        if (kb / KS >= zt0 && kb / KS < zt1) { continue; }
        for (var e: u32 = lid.x; e < KS * AW; e = e + TX * TY) {
            let kk = e / AW;
            As[e] = vec4<f32>(V[vbase + (kb + kk) * tq + (m0 >> 2u) + e - kk * AW]);
        }
        for (var e: u32 = lid.x; e < KS * BW; e = e + TX * TY) {
            let kk = e / BW;
            Bs[e] = U[ubase + (kb + kk) * uq + (n0 >> 2u) + e - kk * BW];
        }
        workgroupBarrier();
        if (on) {
            for (var kk: u32 = 0u; kk < KS; kk = kk + 1u) {
                let a0 = As[kk * AW + tx];
                let a1 = As[kk * AW + TX + tx];
                let b = Bs[kk * BW + ty];
                c00 = fma(a0, vec4<f32>(b.x), c00); c10 = fma(a1, vec4<f32>(b.x), c10);
                c01 = fma(a0, vec4<f32>(b.y), c01); c11 = fma(a1, vec4<f32>(b.y), c11);
                c02 = fma(a0, vec4<f32>(b.z), c02); c12 = fma(a1, vec4<f32>(b.z), c12);
                c03 = fma(a0, vec4<f32>(b.w), c03); c13 = fma(a1, vec4<f32>(b.w), c13);
            }
        }
        workgroupBarrier();
    }
    let co = n0 + ty * 4u;
    let r0 = xi * p.n * tq + co * tq + (m0 >> 2u) + tx;
    let r1 = r0 + TX;
    put(r0, co, c00); put(r0 + tq, co + 1u, c01); put(r0 + 2u * tq, co + 2u, c02); put(r0 + 3u * tq, co + 3u, c03);
    put(r1, co, c10); put(r1 + tq, co + 1u, c11); put(r1 + 2u * tq, co + 2u, c12); put(r1 + 3u * tq, co + 3u, c13);
}
