//! Per-shape kernel choice at build time (`BuildCtx::conv_pick`) and the asynchronous discovery autotune.

use crate::gpu::memory::Buffer;
use crate::model::graph::count_uses;
use crate::{
    build, cand_fits_subgroups, cand_list, cand_name, patch_list, wino_list, Blob, BuildCtx, ConvArgs, Gpu, OpOutput,
    Tensor, TiledOpts, TuneTable, CAND_DIRECT, CAND_DIRECT2, CAND_DIRECT64, CAND_PATCH, CAND_TC, CAND_TILED,
    CAND_TILED16, CAND_TILED8, CAND_TILED88, CAND_TILED8P, CAND_TILEDM32, CAND_TILEDN8, CAND_WINO, CAND_WINO64,
};
use serde_json::Value;
use std::collections::HashMap;

/// A conv of the graph as the builder sees it: the input, the weight name (the packed B matrix is cached per layout
/// in the build context), bias and slope buffers, the channel counts and the stride. `zero`: input channels `[a, b)`
/// that are constant zeros (`TiledOpts::zero`), `(0, 0)` = none.
#[derive(Clone, Copy)]
pub struct ConvOp<'a> {
    pub x: &'a Tensor,
    pub weight: &'a str,
    pub bias: &'a Buffer,
    pub slope: &'a Buffer,
    pub cin: u32,
    pub cout: u32,
    pub stride: u32,
    pub zero: (u32, u32),
}

impl<'a> BuildCtx<'a> {
    /// The steps of one conv with a given kernel candidate (weights cached per layout). `res`: an optional fused
    /// residual add after the activation; the FMA kernels fuse it in their epilogue (or the split-K reduce), the
    /// cooperative-matrix kernels get a separate binary add appended, and the autotuner times both forms.
    pub fn conv_cand(&mut self, op: &ConvOp, cand: u8, res: Option<&Tensor>) -> OpOutput {
        let ConvOp { x, weight: wname, bias, slope, cin, cout, stride, zero } = *op;
        let g = self.gpu;
        let ks = (cand >> 4) as u32;
        let kid = cand & 15;
        if kid == CAND_WINO || kid == CAND_WINO64 {
            let (ub, cinp, np) = self.ubuf_wino(wname, cin, cout);
            let args = ConvArgs { x, weights: &ub, bias, slope, cin, cout, kp: 0, np, cinp, stride };
            return g.conv_wino(&args, kid == CAND_WINO64, zero, res);
        }
        if matches!(kid, CAND_DIRECT | CAND_DIRECT2 | CAND_DIRECT64 | CAND_TC) {
            let (y, mut steps) = match kid {
                CAND_DIRECT => {
                    let (bb, kp, np, cinp) = self.bbuf_tap(wname, cin, cout);
                    g.conv_direct(&ConvArgs { x, weights: &bb, bias, slope, cin, cout, kp, np, cinp, stride })
                }
                CAND_DIRECT2 => {
                    let (bb, kp, np, cinp) = self.bbuf_tap(wname, cin, cout);
                    g.conv_direct2(&ConvArgs { x, weights: &bb, bias, slope, cin, cout, kp, np, cinp, stride })
                }
                CAND_DIRECT64 => {
                    let (bb, kp, np, cinp) = self.bbuf_tap(wname, cin, cout);
                    g.conv_direct64(&ConvArgs { x, weights: &bb, bias, slope, cin, cout, kp, np, cinp, stride })
                }
                _ => {
                    let (bb, kp, np) = self.bbuf(wname, cin, cout);
                    g.conv_tc(&ConvArgs { x, weights: &bb, bias, slope, cin, cout, kp, np, cinp: 0, stride })
                }
            };
            if let Some(r) = res {
                let (z, s2) = g.binary(&y, r, 0);
                steps.extend(s2);
                return (z, steps);
            }
            return (y, steps);
        }
        let (bb, kp, np) = self.bbuf(wname, cin, cout);
        let (variant, tn) = match kid {
            CAND_TILED8 => (1, 32),
            CAND_TILED16 => (0, 16),
            CAND_TILEDN8 => (0, 8),
            CAND_TILED88 => (2, 32),
            CAND_TILEDM32 => (3, 32),
            CAND_TILED8P => (4, 32),
            CAND_PATCH => (5, 32),
            _ => (0, 32),
        };
        let args = ConvArgs { x, weights: &bb, bias, slope, cin, cout, kp, np, cinp: 0, stride };
        g.conv_tiled_with(&args, TiledOpts { variant, ks, tn_small: tn, zero }, res)
    }
    // times each applicable candidate (min of 15) once per shape; FH_NO_AUTOTUNE=1 keeps the fixed routing
    // PERF: convs of one shape with different zero channels (`ConvOp::zero`) share the choice timed on the first one
    pub fn conv_pick(&mut self, op: &ConvOp, res: Option<&Tensor>) -> OpOutput {
        let ConvOp { x, weight: wname, slope, cin, cout, stride, zero, .. } = *op;
        let g = self.gpu;
        let direct_ok =
            g.coop && stride == 1 && x.w.is_multiple_of(16) && cout > 32 && std::env::var_os("FH_NO_DIRECT").is_none();
        let key = (cin, cout, x.h, x.w, stride);
        if let Some(list) = self.discover.as_mut() {
            let (bname, sname) = (
                format!("{}bias", &wname[..wname.len() - 6]),
                if std::ptr::eq(slope, &*g.ones) {
                    None
                } else {
                    Some(format!("{}1.weight", &wname[..wname.len() - 8]))
                },
            );
            list.push(ConvShape {
                w0: wname.to_string(),
                bias: bname,
                slope: sname,
                cin,
                cout,
                h: x.h,
                w: x.w,
                stride,
                zero,
            });
        }
        let (hout, wout) = ((x.h + 2 - 3) / stride + 1, (x.w + 2 - 3) / stride + 1);
        let cands: Vec<u8> = cand_list(g.coop, cout, hout, wout, direct_ok)
            .into_iter()
            .filter(|&c| cand_fits_subgroups(c, g.sub32))
            .chain(wino_list(stride))
            .chain(patch_list(stride))
            .collect();
        // a host's table or a damaged cache file can name a kernel this device lacks or its switches leave out
        let cand = if let Some(&c) = self.tune.get(&key).filter(|c| cands.contains(c)) {
            c
        } else {
            // the autotuner needs blocking GPU timing: native only (the browser pre-tunes via async `autotune`)
            let fixed = cfg!(target_arch = "wasm32") || self.discover.is_some() || !g.autotune || !g.timestamps;
            let c = if fixed {
                if direct_ok {
                    CAND_DIRECT
                } else if g.coop {
                    CAND_TC
                } else {
                    CAND_TILED
                }
            } else {
                let mut best = (f64::INFINITY, if g.coop { CAND_TC } else { CAND_TILED });
                let mut line = String::new();
                // the trials allocate outside the plan's arena and workspace: a trial's buffer handed on to a plan
                // tensor stays live at its larger size, and a cold build would no longer allocate as a tuned one does
                let arena = g.arena.borrow_mut().take();
                let workspace = g.workspace.borrow_mut().take();
                for &cand in &cands {
                    let (_, steps) = self.conv_cand(op, cand, res);
                    #[cfg(not(target_arch = "wasm32"))]
                    let ms = g.gpu_time_ms_n(&steps, 15);
                    #[cfg(target_arch = "wasm32")]
                    let ms = {
                        let _ = &steps;
                        f64::NAN
                    };
                    line += &format!(" {} {:.3}", cand_name(cand), ms);
                    if ms * margin(cand) < best.0 {
                        best = (ms * margin(cand), cand);
                    }
                }
                *g.arena.borrow_mut() = arena;
                *g.workspace.borrow_mut() = workspace;
                if std::env::var_os("FH_TUNE_VERBOSE").is_some() {
                    println!(
                        "  tune {:>3}->{:<3} @{}x{} s{}:{} -> {}",
                        cin,
                        cout,
                        x.w,
                        x.h,
                        stride,
                        line,
                        cand_name(best.1)
                    );
                }
                best.1
            };
            // a fixed choice kept in the cache would keep a later run with autotune from timing the shape
            if !fixed {
                self.tune.insert(key, c);
            }
            c
        };
        self.conv_cand(op, cand, res)
    }
}

/// How much faster than the others the patch kernel must time to be taken: its time counts this much more against
/// theirs, before and after it in the list. Timed alone it beats them by a few percent on shapes where it loses in the
/// plan (FlyHighFG2s 24->24 at 240x132 against Winograd on an RTX 5070 Ti: 3% ahead alone, behind in the plan).
const PATCH_MARGIN: f64 = 1.05;

fn margin(cand: u8) -> f64 {
    if cand & 15 == CAND_PATCH {
        PATCH_MARGIN
    } else {
        1.0
    }
}

#[derive(Clone)]
pub struct ConvShape {
    pub w0: String,
    pub bias: String,
    pub slope: Option<String>,
    pub cin: u32,
    pub cout: u32,
    pub h: u32,
    pub w: u32,
    pub stride: u32,
    pub zero: (u32, u32),
}

/// What to tune: the frame size, fine iterations, phase and internal size of the plan whose conv shapes are timed,
/// and how many timed repetitions per candidate. In a browser timing must not block, so a discovery build collects
/// the shapes and they are timed after.
#[derive(Clone, Copy, Debug)]
pub struct TuneRequest {
    pub w: u32,
    pub h: u32,
    pub k: u32,
    pub t: f32,
    pub iw: u32,
    pub ih: u32,
    pub reps: usize,
}

pub async fn autotune(gpu: &Gpu, blob: &Blob, ops: &[Value], req: &TuneRequest) -> TuneTable {
    let TuneRequest { w, h, k, t, iw, ih, reps } = *req;
    let mut table: TuneTable = HashMap::new();
    if !gpu.timestamps {
        return table;
    }
    let (hp, wp) = (h.div_ceil(32) * 32, w.div_ceil(32) * 32);
    let a = Tensor { buf: gpu.alloc((3 * hp * wp) as usize), c: 3, h: hp, w: wp, c0: 0, scale: 1.0 };
    let b = Tensor { buf: gpu.alloc((3 * hp * wp) as usize), c: 3, h: hp, w: wp, c0: 0, scale: 1.0 };
    let shapes: Vec<ConvShape> = {
        let (ihp, iwp) = (ih.div_ceil(32) * 32, iw.div_ceil(32) * 32);
        let mut env: HashMap<String, Tensor> = HashMap::new();
        let mut plan = Vec::new();
        if (iwp, ihp) != (wp, hp) {
            let (ai, sa) = gpu.interp(&a, ihp, iwp, true);
            let (bi, sb) = gpu.interp(&b, ihp, iwp, true);
            plan.extend(sa);
            plan.extend(sb);
            env.insert("A".into(), ai);
            env.insert("B".into(), bi);
        } else {
            env.insert("A".into(), a.clone());
            env.insert("B".into(), b.clone());
        }
        let mut cx = BuildCtx::new(gpu, blob, k, t, ihp, iwp);
        cx.discover = Some(Vec::new());
        count_uses(ops, &mut cx.uses);
        let rend = ops.iter().rposition(|o| o["op"] == "render_pix");
        let body = match ((iwp, ihp) != (wp, hp), rend) {
            (true, Some(i)) => &ops[..i],
            _ => ops,
        };
        gpu.build_plans(|| build(body, &mut env, &mut plan, &mut cx));
        cx.discover.take().unwrap_or_default()
    };
    let mut cx = BuildCtx::new(gpu, blob, k, t, hp, wp);
    for s in shapes {
        let key = (s.cin, s.cout, s.h, s.w, s.stride);
        if table.contains_key(&key) {
            continue;
        }
        let x = Tensor { buf: gpu.alloc((s.cin * s.h * s.w) as usize), c: s.cin, h: s.h, w: s.w, c0: 0, scale: 1.0 };
        let bias = cx.wb(&s.bias);
        let slope = match &s.slope {
            Some(n) => cx.wb(n),
            None => gpu.ones.clone(),
        };
        let direct_ok = gpu.coop && s.stride == 1 && s.w % 16 == 0 && s.cout > 32;
        let (hout, wout) = ((s.h + 2 - 3) / s.stride + 1, (s.w + 2 - 3) / s.stride + 1);
        let mut best = (f64::INFINITY, if gpu.coop { CAND_TC } else { CAND_TILED });
        let cands = cand_list(gpu.coop, s.cout, hout, wout, direct_ok)
            .into_iter()
            .filter(|&c| cand_fits_subgroups(c, gpu.sub32))
            .chain(wino_list(s.stride))
            .chain(patch_list(s.stride));
        for cand in cands {
            let op = ConvOp {
                x: &x,
                weight: &s.w0,
                bias: &bias,
                slope: &slope,
                cin: s.cin,
                cout: s.cout,
                stride: s.stride,
                zero: s.zero,
            };
            let (_, steps) = cx.conv_cand(&op, cand, None);
            let ms = gpu.gpu_time_ms_async(&steps, reps).await;
            if ms * margin(cand) < best.0 {
                best = (ms * margin(cand), cand);
            }
        }
        table.insert(key, best.1);
    }
    table
}
