enable f16;
enable wgpu_cooperative_matrix;
// conv_fused_direct32.wgsl with the K loop split between two subgroups of a workgroup, their sums added in the
// epilogue: twice the subgroups in flight on a small layer, each B tile still feeding 2 MMAs. NVIDIA's subgroups are
// 32 wide, and the cooperative-matrix kernels run on NVIDIA only.
struct P { cin: u32, h: u32, w: u32, hout: u32, wout: u32, stride: u32, pad: u32, k: u32, kp: u32, n: u32, np: u32, m: u32, cinp: u32, ksplit: u32, residual: u32, _pad0: u32 };
@group(0) @binding(0) var<storage, read> sh: array<f16>;
@group(0) @binding(1) var<storage, read> Bw: array<f16>;
@group(0) @binding(2) var<storage, read> zero: array<f32>;
@group(0) @binding(3) var<storage, read> bias: array<f16>;
@group(0) @binding(4) var<storage, read> slope: array<f16>;
@group(0) @binding(5) var<storage, read_write> outp: array<f16>;
@group(0) @binding(6) var<uniform> p: P;

var<workgroup> tC: array<f32, 4096>;   // [subgroup][half][nt][16][16]

@compute @workgroup_size(64)
fn main(@builtin(workgroup_id) wid: vec3<u32>, @builtin(local_invocation_id) lid: vec3<u32>) {
    let sg = lid.x / 32u;
    let m0 = wid.y * 32u;
    let n0 = wid.x * 64u;
    // each 16-px half has its own (row, x), so wout % 16 == 0 (and m % 32 == 0) suffices
    let oy0 = m0 / p.wout; let x0 = m0 % p.wout;
    let oy1 = (m0 + 16u) / p.wout; let x1 = (m0 + 16u) % p.wout;
    let plane = (p.h + 2u) * p.w;
    let pz = &zero[0];
    var a00 = coopLoad<coop_mat16x16<f32, C>>(pz); var a01 = coopLoad<coop_mat16x16<f32, C>>(pz);
    var a02 = coopLoad<coop_mat16x16<f32, C>>(pz); var a03 = coopLoad<coop_mat16x16<f32, C>>(pz);
    var a10 = coopLoad<coop_mat16x16<f32, C>>(pz); var a11 = coopLoad<coop_mat16x16<f32, C>>(pz);
    var a12 = coopLoad<coop_mat16x16<f32, C>>(pz); var a13 = coopLoad<coop_mat16x16<f32, C>>(pz);
    let kt_count = p.kp / 16u;
    let kt_half = (kt_count + 1u) / 2u;
    for (var kt: u32 = sg * kt_half; kt < min(kt_count, (sg + 1u) * kt_half); kt = kt + 1u) {
        let kbase = kt * 16u;
        let tap = kbase / p.cinp;
        let ci0 = kbase - tap * p.cinp;
        let ky = tap / 3u; let kx = tap % 3u;
        let cbase = (kx * p.cinp + ci0) * plane;
        let pa0 = &sh[cbase + (oy0 + ky) * p.w + x0]; let A0 = coopLoad<coop_mat16x16<f16, A>>(pa0, plane);
        let pa1 = &sh[cbase + (oy1 + ky) * p.w + x1]; let A1 = coopLoad<coop_mat16x16<f16, A>>(pa1, plane);
        let kb = kbase * p.np + n0;
        let pb0 = &Bw[kb];       let B0 = coopLoadT<coop_mat16x16<f16, B>>(pb0, p.np);
        a00 = coopMultiplyAdd(A0, B0, a00); a10 = coopMultiplyAdd(A1, B0, a10);
        let pb1 = &Bw[kb + 16u]; let B1 = coopLoadT<coop_mat16x16<f16, B>>(pb1, p.np);
        a01 = coopMultiplyAdd(A0, B1, a01); a11 = coopMultiplyAdd(A1, B1, a11);
        let pb2 = &Bw[kb + 32u]; let B2 = coopLoadT<coop_mat16x16<f16, B>>(pb2, p.np);
        a02 = coopMultiplyAdd(A0, B2, a02); a12 = coopMultiplyAdd(A1, B2, a12);
        let pb3 = &Bw[kb + 48u]; let B3 = coopLoadT<coop_mat16x16<f16, B>>(pb3, p.np);
        a03 = coopMultiplyAdd(A0, B3, a03); a13 = coopMultiplyAdd(A1, B3, a13);
    }
    let t0 = sg * 2048u;
    let q00 = &tC[t0];         coopStoreT(a00, q00, 16u); let q01 = &tC[t0 + 256u];  coopStoreT(a01, q01, 16u);
    let q02 = &tC[t0 + 512u];  coopStoreT(a02, q02, 16u); let q03 = &tC[t0 + 768u];  coopStoreT(a03, q03, 16u);
    let q10 = &tC[t0 + 1024u]; coopStoreT(a10, q10, 16u); let q11 = &tC[t0 + 1280u]; coopStoreT(a11, q11, 16u);
    let q12 = &tC[t0 + 1536u]; coopStoreT(a12, q12, 16u); let q13 = &tC[t0 + 1792u]; coopStoreT(a13, q13, 16u);
    workgroupBarrier();
    for (var e: u32 = lid.x; e < 2048u; e = e + 64u) {
        let half = e / 1024u; let rem1 = e % 1024u;
        let nt = rem1 / 256u; let rem = rem1 % 256u; let r = rem / 16u; let c = rem % 16u;
        let co = n0 + nt * 16u + c;
        if (co < p.n) {
            var val = tC[e] + tC[2048u + e] + f32(bias[co]);
            val = select(f32(slope[co]) * val, val, val > 0.0);
            let oy = select(oy0, oy1, half == 1u); let xs = select(x0, x1, half == 1u);
            outp[(co * p.hout + oy) * p.wout + xs + r] = f16(val);
        }
    }
}
