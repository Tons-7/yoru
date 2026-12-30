//! The conv kernels: naive, cooperative-matrix (tensor cores), portable tiled FMA with split-K, direct.

use crate::gpu::memory::Buffer;
use crate::{workgroups_2d, ConvParams, Gpu, ImplicitGemmParams, OpOutput, ShiftParams, SplitKParams, Step, Tensor};
use std::rc::Rc;

/// A 3x3 convolution as the kernels take it: the input, the packed weights with the paddings they were packed with
/// (`buildb`: kp = ceil16(cin * 9), np = cout padded to 32 or 64, cinp 0; `buildb_tap`: kp = 9 * cinp, np = cout padded
/// to 64), bias and PReLU slope per output channel (slope 1 = no activation), the stride.
#[derive(Clone, Copy)]
pub struct ConvArgs<'a> {
    pub x: &'a Tensor,
    pub weights: &'a Buffer,
    pub bias: &'a Buffer,
    pub slope: &'a Buffer,
    pub cin: u32,
    pub cout: u32,
    pub kp: u32,
    pub np: u32,
    pub cinp: u32,
    pub stride: u32,
}

/// How the portable tiled kernel is instantiated (the autotuner's knobs). `variant` (cout > 32): 0 = tconv 64x64
/// (256 thr, 4x4), 1 = tconv8 128x64 (256 thr, 8x4), 2 = tconv88 128x64 (128 thr, 8x8), 3 = tconvm32 32x64 (128 thr,
/// 4x4), 4 = tconv8p (tconv8 with register prefetch); any cout: 5 = tconvp (tconv's tile over a 16x4 output patch,
/// 16x8 x 32 ch for cout <= 32), 6 = tconvp8 (8x8 patch, microbench). `ks`: split-K count, 0 = heuristic (fill >= 512
/// workgroups, <= 8 splits). `tn_small` (cout <= 32): N tile 32 / 16 / 8 (B is padded to 32 columns so any of them may
/// read it). `zero`: input channels `[a, b)` that hold zeros on every run (a concat of constant zero tensors); the K
/// tiles wholly inside them are left out, which changes no bit of the output. `(0, 0)` = none.
#[derive(Clone, Copy)]
pub struct TiledOpts {
    pub variant: u8,
    pub ks: u32,
    pub tn_small: u32,
    pub zero: (u32, u32),
}
impl Default for TiledOpts {
    fn default() -> Self {
        TiledOpts { variant: 0, ks: 0, tn_small: 32, zero: (0, 0) }
    }
}

// the K tiles (16 columns, K = ci * 9 + tap) that lie wholly inside the zero channels, packed for the kernel
fn zero_tiles(zero: (u32, u32)) -> u32 {
    let (a, b) = ((zero.0 * 9).div_ceil(16), zero.1 * 9 / 16);
    if b > a && b < 1 << 16 {
        a | b << 16
    } else {
        0
    }
}

fn out_size(x: &Tensor, stride: u32) -> (u32, u32) {
    ((x.h + 2 - 3) / stride + 1, (x.w + 2 - 3) / stride + 1) // 3x3, pad 1
}

impl Gpu {
    /// The reference conv: one thread per output element, the torch weight layout as is (`conv.wgsl`). `c.weights` is
    /// the raw `[cout][cin][3][3]` buffer, `kp` / `np` / `cinp` are not used; `act` 1 = PReLU with `c.slope`, 0 = none.
    pub fn conv(&self, c: &ConvArgs, act: u32) -> OpOutput {
        let (x, cout, stride) = (c.x, c.cout, c.stride);
        let (hout, wout) = out_size(x, stride);
        let out = self.alloc((cout * hout * wout) as usize);
        let p = ConvParams { cin: x.c, cout, h: x.h, w: x.w, hout, wout, stride, pad: 1, act, _a: 0, _b: 0, _c: 0 };
        let s = self.compute_step(
            "conv",
            &[&x.buf, c.weights, c.bias, c.slope],
            bytemuck::bytes_of(&p),
            &out,
            workgroups_2d(wout, hout, cout),
        );
        (Tensor { buf: out, c: cout, h: hout, w: wout, c0: 0, scale: 1.0 }, vec![s])
    }
}

impl Gpu {
    /// Pack torch `[cout][cin][3][3]` weights as the implicit-GEMM B matrix `[kp][np]` (ci-major K padded to 16, N
    /// padded to 32 or 64); returns the buffer and the paddings.
    pub fn buildb(&self, wf: &[f32], cin: u32, cout: u32) -> (Rc<Buffer>, u32, u32) {
        let k = cin * 9;
        let kp = k.div_ceil(16) * 16;
        let nblk = if cout <= 32 { 32 } else { 64 };
        let np = cout.div_ceil(nblk) * nblk;
        let mut b = vec![0f32; (kp * np) as usize];
        for co in 0..cout as usize {
            for kk in 0..(k as usize) {
                b[kk * np as usize + co] = wf[co * k as usize + kk];
            }
        }
        (self.buf(&b), kp, np)
    }
    fn gemm_params(&self, c: &ConvArgs, hout: u32, wout: u32, ksplit: u32, residual: u32) -> ImplicitGemmParams {
        self.gemm_params_z(c, (hout, wout), ksplit, residual, 0)
    }
    fn gemm_params_z(
        &self,
        c: &ConvArgs,
        out: (u32, u32),
        ksplit: u32,
        residual: u32,
        zskip: u32,
    ) -> ImplicitGemmParams {
        let (hout, wout) = out;
        ImplicitGemmParams {
            cin: c.cin,
            h: c.x.h,
            w: c.x.w,
            hout,
            wout,
            stride: c.stride,
            pad: 1,
            k: c.cin * 9,
            kp: c.kp,
            n: c.cout,
            np: c.np,
            m: hout * wout,
            cinp: c.cinp,
            ksplit,
            residual,
            zskip,
        }
    }
    /// Cooperative-matrix implicit GEMM (`fused` / `fused2`): A gathered from the input per 16-pixel tile.
    pub fn conv_tc(&self, c: &ConvArgs) -> OpOutput {
        let (hout, wout) = out_size(c.x, c.stride);
        let mp = (hout * wout).div_ceil(16) * 16;
        let out = self.alloc((c.cout * hout * wout) as usize);
        let ip = self.gemm_params(c, hout, wout, 0, 0);
        let nblk = if c.cout <= 32 { 32u32 } else { 64u32 };
        let ker = if c.cout <= 32 { "fused2" } else { "fused" };
        let s1 = self.compute_step(
            ker,
            &[&c.x.buf, c.weights, &self.zero, c.bias, c.slope],
            bytemuck::bytes_of(&ip),
            &out,
            (c.np / nblk, mp / 16, 1),
        );
        (Tensor { buf: out, c: c.cout, h: hout, w: wout, c0: 0, scale: 1.0 }, vec![s1])
    }
    /// Portable tiled FMA conv (no cooperative matrix): the browser / non-NVIDIA path, default tile and heuristic
    /// split-K. Same B layout as `conv_tc`.
    pub fn conv_tiled(&self, c: &ConvArgs) -> OpOutput {
        self.conv_tiled_with(c, TiledOpts::default(), None)
    }
    /// The tiled conv with explicit tile / split-K choices (`TiledOpts`). Split-K when the tile grid is too small to
    /// fill the GPU: the kernel writes f32 partials `[z][n][m]` and `splitk_reduce` applies bias, PReLU and the
    /// residual. `FH_KSPLIT=<n>` forces a split count. `res`: fused residual (out = f16(prelu(conv)) + res), a plain
    /// tensor of the output's shape.
    pub fn conv_tiled_with(&self, c: &ConvArgs, opts: TiledOpts, res: Option<&Tensor>) -> OpOutput {
        let (hout, wout) = out_size(c.x, c.stride);
        let m = hout * wout;
        let cout = c.cout;
        let out = self.alloc((cout * hout * wout) as usize);
        debug_assert!(res.is_none_or(|r| r.is_plain() && r.c == cout && r.h == hout && r.w == wout));
        // the residual dummy must differ from the `part` one: a buffer can't be bound read-only and read-write at once
        let resb: &Buffer = res.map(|r| &*r.buf).unwrap_or(&self.ones);
        let res_on = res.is_some() as u32;
        // the patch kernels (`conv_patch.wgsl`): the tiles of tconv / tconv32 over output patches instead of row
        // strips, so the same split-K heuristic; strides above 2 (none in the models) keep the row strip
        let patch = matches!(opts.variant, 5 | 6) && c.stride <= 2;
        let s2 = c.stride == 2;
        // (kernel, patch width, patch height)
        let pk = match (cout <= 32, opts.variant == 6, s2) {
            (true, _, false) => ("tconvp32", 16u32, 8u32),
            (true, _, true) => ("tconvp32s2", 16, 8),
            (false, false, false) => ("tconvp", 16, 4),
            (false, false, true) => ("tconvps2", 16, 4),
            (false, true, false) => ("tconvp8", 8, 8),
            (false, true, true) => ("tconvp8s2", 8, 8),
        };
        let (ker, tm, tn) = if patch {
            (pk.0, pk.1 * pk.2, if cout <= 32 { 32 } else { 64 })
        } else if cout <= 32 {
            (
                match opts.tn_small {
                    8 => "tconvn8",
                    16 => "tconv16",
                    _ => "tconv32",
                },
                128u32,
                opts.tn_small,
            )
        } else {
            match opts.variant {
                1 => ("tconv8", 128u32, 64u32),
                2 => ("tconv88", 128, 64),
                3 => ("tconvm32", 32, 64),
                4 => ("tconv8p", 128, 64),
                _ => ("tconv", 64, 64),
            }
        };
        debug_assert!(c.np.is_multiple_of(tn));
        let (gx, gy) = (if cout <= 32 { cout.div_ceil(tn) } else { c.np / tn }, m.div_ceil(tm));
        let gy_run = if patch { wout.div_ceil(pk.1) * hout.div_ceil(pk.2) } else { gy };
        let kt_count = c.kp / 16;
        let mut ksplit = if opts.ks > 0 {
            opts.ks.min(kt_count.max(1))
        } else if gx * gy >= 512 {
            1
        } else {
            512_u32.div_ceil(gx * gy).min(8).min(kt_count.max(1))
        };
        if let Some(v) = std::env::var("FH_KSPLIT").ok().and_then(|s| s.parse::<u32>().ok()) {
            ksplit = v.max(1).min(kt_count.max(1));
        }
        // the reduce takes four outputs of one channel a thread: a plane of a size not a multiple of 4 (a coarse
        // cascade level) gets no split
        if !m.is_multiple_of(4) {
            ksplit = 1;
        }
        // partials are f32 [z][n][m]: keep them under 32 MB (big-M convs never need the split anyway)
        while ksplit > 1 && (ksplit * cout * m) as u64 * 4 > 32 << 20 {
            ksplit -= 1;
        }
        // tconv8p stages one tile ahead and reads none of this; FH_NO_ZSKIP=1 runs every tile (A/B)
        let all = (opts.variant == 4 && cout > 32) || std::env::var_os("FH_NO_ZSKIP").is_some();
        let zskip = if all { 0 } else { zero_tiles(opts.zero) };
        debug_assert!(opts.zero.1 <= c.cin);
        let ip = self.gemm_params_z(c, (hout, wout), ksplit, if ksplit <= 1 { res_on } else { 0 }, zskip);
        let ins = [&*c.x.buf, c.weights, c.bias, c.slope];
        if ksplit <= 1 {
            let s =
                self.compute_step_ex(ker, &ins, bytemuck::bytes_of(&ip), &out, &[&self.zero, resb], (gx, gy_run, 1));
            return (Tensor { buf: out, c: cout, h: hout, w: wout, c0: 0, scale: 1.0 }, vec![s]);
        }
        let part = self.alloc_f32((ksplit * cout * m) as usize);
        self.note_scratch(&part);
        let s1 = self.compute_step_ex(ker, &ins, bytemuck::bytes_of(&ip), &out, &[&part, resb], (gx, gy_run, ksplit));
        let rp = SplitKParams { n: cout, m, splits: ksplit, residual: res_on };
        let s2 = self.compute_step_ex(
            "skreduce",
            &[&part, c.bias, c.slope],
            bytemuck::bytes_of(&rp),
            &out,
            &[resb],
            crate::ops::step::workgroups_1d((cout * m / 4).div_ceil(256)),
        );
        (Tensor { buf: out, c: cout, h: hout, w: wout, c0: 0, scale: 1.0 }, vec![s1, s2])
    }
    /// Winograd F(4x4,3x3) weights U = G g G^T, f32 `[36][cinp][np]` (cinp = ceil16(cin), np = ceil128(cout), zero
    /// padded) for `conv_wino`. Returns the buffer, cinp and np.
    pub fn buildu_wino(&self, wf: &[f32], cin: u32, cout: u32) -> (Rc<Buffer>, u32, u32) {
        const G: [[f64; 3]; 6] = [
            [0.25, 0.0, 0.0],
            [-1.0 / 6.0, -1.0 / 6.0, -1.0 / 6.0],
            [-1.0 / 6.0, 1.0 / 6.0, -1.0 / 6.0],
            [1.0 / 24.0, 1.0 / 12.0, 1.0 / 6.0],
            [1.0 / 24.0, -1.0 / 12.0, 1.0 / 6.0],
            [0.0, 0.0, 1.0],
        ];
        let (cinp, np) = (cin.div_ceil(16) * 16, cout.div_ceil(128) * 128);
        let (ci_n, np_u) = (cinp as usize, np as usize);
        let mut u = vec![0f32; 36 * ci_n * np_u];
        for co in 0..cout as usize {
            for ci in 0..cin as usize {
                let g = |y: usize, x: usize| wf[(co * cin as usize + ci) * 9 + y * 3 + x] as f64;
                let mut gg = [[0f64; 3]; 6];
                for (i, row) in gg.iter_mut().enumerate() {
                    for (x, v) in row.iter_mut().enumerate() {
                        *v = (0..3).map(|y| G[i][y] * g(y, x)).sum();
                    }
                }
                for i in 0..6 {
                    for j in 0..6 {
                        let v: f64 = (0..3).map(|x| gg[i][x] * G[j][x]).sum();
                        u[((i * 6 + j) * ci_n + ci) * np_u + co] = v as f32;
                    }
                }
            }
        }
        (self.buf_f32(&u), cinp, np)
    }
    /// Winograd F(4x4,3x3) conv, stride 1: input transform to V `[36][cinp][tiles]`, one GEMM per transform point
    /// against `buildu_wino`'s U (`c.weights`, `c.cinp`, `c.np`), output transform with bias, PReLU and the optional
    /// residual. A quarter of the multiplies of the direct conv; V (in the tensor type) and the f32 M cost memory
    /// traffic, so the autotuner decides per shape. `tm64`: the 64-tile GEMM block. `zero`: input channels known to be zero (skipped in 16s).
    pub fn conv_wino(&self, c: &ConvArgs, tm64: bool, zero: (u32, u32), res: Option<&Tensor>) -> OpOutput {
        debug_assert!(c.stride == 1);
        let (h, w, cin, cout) = (c.x.h, c.x.w, c.cin, c.cout);
        let tw = w.div_ceil(4);
        let tiles = tw * h.div_ceil(4);
        let tm = if tm64 { 64 } else { 128 };
        let tiles_p = tiles.div_ceil(tm) * tm;
        let (za, zb) = (zero.0.div_ceil(16), zero.1 / 16);
        let zskip = if zb > za { za | zb << 16 } else { 0 };
        let v = self.alloc((36 * c.cinp * tiles_p) as usize);
        let m = self.alloc_f32((36 * cout * tiles_p) as usize);
        self.note_scratch(&v);
        self.note_scratch(&m);
        let out = self.alloc((cout * h * w) as usize);
        debug_assert!(res.is_none_or(|r| r.is_plain() && r.c == cout && r.h == h && r.w == w));
        let resb: &Buffer = res.map(|r| &*r.buf).unwrap_or(&self.ones);
        // V in f16 is clamped to its largest finite value (wino4_in.wgsl); 0 = no clamp, the f32 path
        let vmax: f32 = if self.f32_mode { 0.0 } else { 65504.0 };
        let pin: [u32; 12] = [cin, h, w, tw, tiles, tiles_p, c.cinp, zskip, vmax.to_bits(), 0, 0, 0];
        let pg: [u32; 8] = [c.cinp, cout, c.np, tiles_p, zskip, 0, 0, 0];
        let pout: [u32; 8] = [cout, h, w, tw, tiles, tiles_p, res.is_some() as u32, 0];
        let s1 = self.compute_step("wino4_in", &[&c.x.buf], bytemuck::bytes_of(&pin), &v, (tiles_p / 64, c.cinp, 1));
        let gemm = if tm64 { "wino_gemm64" } else { "wino_gemm" };
        let s2 = self.compute_step(
            gemm,
            &[&v, c.weights],
            bytemuck::bytes_of(&pg),
            &m,
            (cout.div_ceil(64), tiles_p / tm, 36),
        );
        let s3 = self.compute_step_ex(
            "wino4_out",
            &[&m, c.bias, c.slope],
            bytemuck::bytes_of(&pout),
            &out,
            &[resb],
            (tiles.div_ceil(64), cout, 1),
        );
        (Tensor { buf: out, c: cout, h, w, c0: 0, scale: 1.0 }, vec![s1, s2, s3])
    }
    /// Pack weights tap-major for the direct kernels: kcol = tap * cinp + ci with cinp = ceil16(cin), so a 16-wide K
    /// block never straddles a (ky, kx) tap; N padded to the 64-channel tile. Returns the buffer, kp, np and cinp.
    pub fn buildb_tap(&self, wf: &[f32], cin: u32, cout: u32) -> (Rc<Buffer>, u32, u32, u32) {
        let cinp = cin.div_ceil(16) * 16;
        let kp = 9 * cinp;
        let np = cout.div_ceil(64) * 64;
        let mut b = vec![0f32; (kp * np) as usize];
        for co in 0..cout as usize {
            for ci in 0..cin as usize {
                for tap in 0..9usize {
                    b[(tap * cinp as usize + ci) * np as usize + co] = wf[(co * cin as usize + ci) * 9 + tap];
                }
            }
        }
        (self.buf(&b), kp, np, cinp)
    }
    /// The 64-pixel cooperative-matrix kernel of the microbench (`fused4`). `mode` is its ablation mask (1 skip gather,
    /// 2 skip B staging, 4 skip MMA; 0 = the real kernel), carried in the `ksplit` slot of the parameters.
    pub fn conv_tc4(&self, c: &ConvArgs, mode: u32) -> OpOutput {
        let (hout, wout) = out_size(c.x, c.stride);
        let mp = (hout * wout).div_ceil(64) * 64;
        let out = self.alloc((c.cout * hout * wout) as usize);
        let ip = self.gemm_params(c, hout, wout, mode, 0);
        let s = self.compute_step(
            "fused4",
            &[&c.x.buf, c.weights, &self.zero, c.bias, c.slope],
            bytemuck::bytes_of(&ip),
            &out,
            (c.np / 64, mp / 64, 1),
        );
        (Tensor { buf: out, c: c.cout, h: hout, w: wout, c0: 0, scale: 1.0 }, vec![s])
    }
    // the kernel writes the padding too (arena buffers are not zeroed)
    pub fn xshift3(&self, x: &Tensor, cinp: u32) -> (Rc<Buffer>, Step) {
        let out = self.alloc((3 * cinp * (x.h + 2) * x.w) as usize);
        self.note_scratch(&out);
        let sp = ShiftParams { cin: x.c, cinp, h: x.h, w: x.w };
        debug_assert!(x.w.is_multiple_of(8)); // one thread per 8 consecutive x (vec4<u32> store)
        let s = self.compute_step(
            "xshift",
            &[&x.buf],
            bytemuck::bytes_of(&sp),
            &out,
            ((x.w / 8).div_ceil(64), x.h + 2, 3 * cinp),
        );
        (out, s)
    }
    /// Stride-1 conv with the A tile loaded straight from the shifted input (no gather); needs x.w % 16 == 0 and the
    /// tap-major weights of `buildb_tap`.
    pub fn conv_direct(&self, c: &ConvArgs) -> OpOutput {
        let x = c.x;
        debug_assert!(x.w.is_multiple_of(16) && c.stride == 1);
        let (h, w) = (x.h, x.w);
        let m = h * w;
        let (sh, s0) = self.xshift3(x, c.cinp);
        let out = self.alloc((c.cout * h * w) as usize);
        let ip = self.gemm_params(c, h, w, 0, 0);
        // 32-pixel register-blocked variant when a tile cannot cross a row; FH_DIRECT16 forces the 16-pixel one (A/B)
        let wide = w % 16 == 0 && m % 32 == 0 && std::env::var_os("FH_DIRECT16").is_none();
        let (ker, gy) = if wide { ("fdirect32", m / 32) } else { ("fdirect", m / 16) };
        let s1 = self.compute_step(
            ker,
            &[&sh, c.weights, &self.zero, c.bias, c.slope],
            bytemuck::bytes_of(&ip),
            &out,
            (c.np / 64, gy, 1),
        );
        (Tensor { buf: out, c: c.cout, h, w, c0: 0, scale: 1.0 }, vec![s0, s1])
    }
    /// `conv_direct` with the K loop split between two subgroups of a workgroup (`fdirect32k2`): twice the
    /// subgroups in flight on a small layer (four were slower again); the one-subgroup kernel where a 32-pixel tile
    /// could cross a row.
    pub fn conv_direct2(&self, c: &ConvArgs) -> OpOutput {
        let x = c.x;
        let (h, w) = (x.h, x.w);
        let m = h * w;
        if !(w % 16 == 0 && m % 32 == 0) {
            return self.conv_direct(c);
        }
        let (sh, s0) = self.xshift3(x, c.cinp);
        let out = self.alloc((c.cout * h * w) as usize);
        let ip = self.gemm_params(c, h, w, 0, 0);
        let s1 = self.compute_step(
            "fdirect32k2",
            &[&sh, c.weights, &self.zero, c.bias, c.slope],
            bytemuck::bytes_of(&ip),
            &out,
            (c.np / 64, m / 32, 1),
        );
        (Tensor { buf: out, c: c.cout, h, w, c0: 0, scale: 1.0 }, vec![s0, s1])
    }
    /// 64-pixel register-blocked direct kernel (16 accumulators); a partial last tile is allowed (m % 64 != 0).
    pub fn conv_direct64(&self, c: &ConvArgs) -> OpOutput {
        let x = c.x;
        debug_assert!(x.w.is_multiple_of(16) && c.stride == 1);
        let (h, w) = (x.h, x.w);
        let m = h * w;
        let (sh, s0) = self.xshift3(x, c.cinp);
        let out = self.alloc((c.cout * h * w) as usize);
        let ip = self.gemm_params(c, h, w, 0, 0);
        let s1 = self.compute_step(
            "fdirect64",
            &[&sh, c.weights, &self.zero, c.bias, c.slope],
            bytemuck::bytes_of(&ip),
            &out,
            (c.np / 64, m.div_ceil(64), 1),
        );
        (Tensor { buf: out, c: c.cout, h, w, c0: 0, scale: 1.0 }, vec![s0, s1])
    }
}
