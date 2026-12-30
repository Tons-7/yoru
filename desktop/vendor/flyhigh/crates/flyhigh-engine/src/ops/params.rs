//! Uniform parameter structs of the kernels (`#[repr(C)]`, one per shader).

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ConvParams {
    pub cin: u32,
    pub cout: u32,
    pub h: u32,
    pub w: u32,
    pub hout: u32,
    pub wout: u32,
    pub stride: u32,
    pub pad: u32,
    pub act: u32,
    pub _a: u32,
    pub _b: u32,
    pub _c: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct InterpParams {
    pub c: u32,
    pub ih: u32,
    pub iw: u32,
    pub oh: u32,
    pub ow: u32,
    pub aa: u32,
    pub c0: u32,
    pub scale: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct PoolParams {
    pub c: u32,
    pub h: u32,
    pub w: u32,
    pub oh: u32,
    pub ow: u32,
    pub k: u32,
    pub _a: u32,
    pub _b: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FineAParams {
    pub h: u32,
    pub w: u32,
    pub ia0: u32,
    pub ib0: u32,
    pub fa0: u32,
    pub fb0: u32,
    pub fs: f32,
    pub isa: f32,
    pub isb: f32,
    pub ls: f32,
    pub _b: u32,
    pub _c: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct FineBParams {
    pub h: u32,
    pub w: u32,
    pub cf: u32,
    pub ctot: u32,
    pub cinp: u32,
    pub fa0: u32,
    pub fb0: u32,
    pub f0a: u32,
    pub f0b: u32,
    pub fl0: u32,
    pub nfl: u32,
    pub h0: u32,
    pub nh: u32,
    pub radius: u32,
    pub span: u32,
    pub _a: u32,
    pub fs: f32,
    pub isa: f32,
    pub isb: f32,
    pub fls: f32,
    pub hs: f32,
    pub _b: f32,
    pub _c: f32,
    pub _d: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct WarpParams {
    pub c: u32,
    pub h: u32,
    pub w: u32,
    pub f0: u32,
    pub i0: u32,
    pub fs: f32,
    pub is: f32,
    pub _a: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct BinaryParams {
    pub c: u32,
    pub h: u32,
    pub w: u32,
    pub cb: u32,
    pub op: u32,
    pub a0: u32,
    pub b0: u32,
    pub _a: u32,
    pub sa: f32,
    pub sb: f32,
    pub _b: u32,
    pub _c: u32,
} // 12 u32
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct UnaryParams {
    pub c: u32,
    pub h: u32,
    pub w: u32,
    pub op: u32,
    pub a: f32,
    pub b: f32,
    pub c0: u32,
    pub scale: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct LumaParams {
    pub h: u32,
    pub w: u32,
    pub c0: u32,
    pub scale: f32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct SadParams {
    pub h: u32,
    pub w: u32,
    pub radius: u32,
    pub span: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Shape3Params {
    pub c: u32,
    pub h: u32,
    pub w: u32,
    pub _a: u32,
}
/// `splitk_reduce.wgsl`: sum the split-K partials `[splits][n][m]`, bias, PReLU, optional residual.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct SplitKParams {
    pub n: u32,
    pub m: u32,
    pub splits: u32,
    pub residual: u32,
}
/// anchor_motion.wgsl: the pair flow's grid, the sample distance in its cells, its unit in frame pixels.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct AnchorMotionParams {
    pub h: u32,
    pub w: u32,
    pub c0: u32,
    pub step: i32,
    pub sx: f32,
    pub sy: f32,
    pub _a: u32,
    pub _b: u32,
}
/// anchor_edges.wgsl: the frame, its cells (`options::anchor_cell`), its tiles of 4 x 4 cells, the motion's grid and
/// that grid's cells per cell, frame pixels a cell side and the frame's lines / 1080.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct AnchorEdgesParams {
    pub w: u32,
    pub h: u32,
    pub cw: u32,
    pub ch: u32,
    pub tw: u32,
    pub th: u32,
    pub mw: u32,
    pub mh: u32,
    pub ux: f32,
    pub uy: f32,
    pub cell: f32,
    pub k: f32,
}
/// anchor_raise.wgsl: the static plane (frame and padded), the tiles of `dense`, frame pixels a plane cell, protecting
/// age; anchor_hold.wgsl's cells (plane positions a side, 0 without them), their grid (valid and padded), the reach of
/// the hold into nearly unchanged cells; frame pixels a side of a tile of `dense`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct AnchorRaiseParams {
    pub w: u32,
    pub h: u32,
    pub wp: u32,
    pub hp: u32,
    pub tw: u32,
    pub th: u32,
    pub scale: u32,
    pub min_age: f32,
    pub hold: u32,
    pub hw: u32,
    pub hh: u32,
    pub hwp: u32,
    pub hhp: u32,
    pub reach: u32,
    pub tile: f32,
    pub _b: u32,
}
/// anchor_hold.wgsl: its grid of cells (valid and padded), the frame, frame pixels a cell and a static plane position,
/// the plane's 8 x 8 tiles, the motion's grid and that grid's cells per hold cell, the frame's lines / 1080.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct AnchorHoldParams {
    pub w: u32,
    pub h: u32,
    pub wp: u32,
    pub hp: u32,
    pub fw: u32,
    pub fh: u32,
    pub cell: u32,
    pub pscale: u32,
    pub tw: u32,
    pub th: u32,
    pub mw: u32,
    pub mh: u32,
    pub ux: f32,
    pub uy: f32,
    pub k: f32,
    pub _a: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct StaticParams {
    pub w: u32,
    pub h: u32,
    pub wp: u32,
    pub hp: u32,
    pub thr: f32,
    pub min_age: f32,
    pub use_mask: u32,
    /// keep_static_lock.wgsl: the state's per-pixel planes before its tile locks.
    pub planes: u32,
    /// The source frame's size and how many of its pixels a side one cell of the plane covers (1, or 2 for the
    /// half-resolution protection of the fast path: keep_static_change_tex.wgsl, keep_static_age_tex.wgsl).
    pub fw: u32,
    pub fh: u32,
    pub scale: u32,
    pub _a: u32,
}
impl StaticParams {
    /// Automatic protection (unchanged pixels age up to the protecting age) and / or the host's mask (age 255 at
    /// once). Without the automatic part the threshold never matches, and a protecting age of 2 keeps age 0 clear
    /// of the two-pair ramp of the apply pass. `w`, `h`: the plane the kernel covers.
    pub fn new(net: &crate::NetOpts, w: u32, h: u32, wp: u32, hp: u32) -> StaticParams {
        StaticParams {
            w,
            h,
            wp,
            hp,
            thr: if net.keep_static { (net.static_tolerance.min(255) as f32 + 0.5) / 255.0 } else { 0.0 },
            min_age: net.protecting_age() as f32,
            use_mask: net.protection_mask as u32,
            planes: 0,
            fw: w,
            fh: h,
            scale: 1,
            _a: 0,
        }
    }
    /// The plane at `scale` cells a side per cell over a `fw` x `fh` source frame.
    pub fn scaled(self, fw: u32, fh: u32, scale: u32) -> StaticParams {
        StaticParams { fw, fh, scale, ..self }
    }
}
/// keep_static_change_tex.wgsl: `StaticParams`, and FH_Anchor's hold cells (plane positions a side, 0 without the hold)
/// with their padded row.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ChangeParams {
    pub s: StaticParams,
    pub hold: u32,
    pub hwp: u32,
    pub _a: u32,
    pub _b: u32,
}
/// near_d.wgsl / near_apply.wgsl
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct NearParams {
    pub h: u32,
    pub w: u32,
    pub hq: u32,
    pub wq: u32,
    pub f0: u32,
    pub fsx: f32,
    pub fsy: f32,
    /// near_apply_static: the protection's minimum age, bit 16 the age tile maxima
    pub prot: u32,
}
/// near_k.wgsl
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct NearKParams {
    pub hq: u32,
    pub wq: u32,
    pub r: u32,
    pub _a: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct RenderParams {
    pub h: u32,
    pub w: u32,
    pub hq: u32,
    pub wq: u32,
    pub f0: u32,
    pub v0: u32,
    pub fsx: f32,
    pub fsy: f32,
    pub vs: f32,
    /// bicubic source sampling (else bilinear)
    pub cubic: u32,
    /// static protection: pixels whose age reaches this are overlays, not world (0 = off)
    pub min_age: u32,
    /// mode word (render.wgsl): bit 0 decisive blend, bit 1 still test, bit 2 nearest-source regions, bit 3 the age
    /// plane's tile map is bound, bit 4 the fourth visibility class (in place, FlyHighFG2)
    pub decisive: u32,
    /// the phase, for the in-place class
    pub t: f32,
    pub _a: u32,
    pub _b: u32,
    pub _c: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct GmatchParams {
    pub c: u32,
    pub h: u32,
    pub w: u32,
    /// the first workgroup along x: a dispatch cut in parts (`gpu::slices::split_step`) runs one range each
    pub x0: u32,
    /// the similarity scale, exp of the model's learned log scale
    pub s: f32,
    pub _b: u32,
    pub _c: u32,
    pub _d: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ImplicitGemmParams {
    pub cin: u32,
    pub h: u32,
    pub w: u32,
    pub hout: u32,
    pub wout: u32,
    pub stride: u32,
    pub pad: u32,
    pub k: u32,
    pub kp: u32,
    pub n: u32,
    pub np: u32,
    pub m: u32,
    pub cinp: u32,
    /// split-K count of the tiled kernels (dispatch z = split); the microbench-only fused4 reads this slot as its
    /// ablation mask
    pub ksplit: u32,
    /// fused residual add after the activation (tiled kernels, split-K off)
    pub residual: u32,
    /// tiled kernels: K tiles [low 16 bits, high 16 bits) that read only input channels known to be zero and are
    /// left out; 0 = none
    pub zskip: u32,
} // 16 u32 = 64 B (uniform struct size)
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct EpilogueParams {
    pub cout: u32,
    pub hout: u32,
    pub wout: u32,
    pub npad: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ShiftParams {
    pub cin: u32,
    pub cinp: u32,
    pub h: u32,
    pub w: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct ChannelCopyParams {
    pub hw2: u32,
    pub ctot: u32,
    pub e: [u32; 7],
    pub o: [u32; 7],
    pub dst0: u32,
    pub s: [f32; 7],
    pub _a: u32,
    pub _b: u32,
    pub _c: u32,
    pub _d: u32,
} // 28 u32: per-input channel offset + scale (views)

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct RgbaParams {
    pub w: u32,
    pub h: u32,
    pub wp: u32,
    pub hp: u32,
}
