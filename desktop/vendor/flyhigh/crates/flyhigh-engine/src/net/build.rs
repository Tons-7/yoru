//! Graph to plan: the build context (caches, liveness, pinning), `build`, `build_network` and the pair / mid split.

use crate::gmhs;
use crate::gpu::alloc::Workspace;
use crate::gpu::memory::Buffer;
use crate::model::graph::count_uses;
use crate::model::graph::count_uses_unrolled;
use crate::ops::params::AnchorMotionParams;
use crate::{
    mid_start, names, workgroups_2d, Blob, ConvArgs, ConvOp, ConvShape, Gpu, NetOpts, OpOutput, RenderInputs,
    RenderOpts, RenderParams, StaticParams, Step, Tensor, TuneTable, UnaryParams,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub type PhaseDep = (Rc<Buffer>, Box<dyn Fn(f32) -> Vec<u8>>);
pub fn set_t(gpu: &Gpu, deps: &[PhaseDep], t: f32) {
    for (b, f) in deps {
        gpu.queue.write_buffer(b.raw(), b.offset(), &f(t));
    }
}

type PackKey = (String, u32, u32);

#[derive(Default)]
pub(crate) struct PlanResources {
    weights: Weights,
    pub(crate) render: Option<Rc<Buffer>>,
    pub(crate) workspace: Option<Workspace>,
    pub(crate) layout_mismatch: bool,
    pub(crate) carry: Option<CarriedPair>,
    /// Static protection's counters and the protection mask, one for every pair session of a generator: the counters
    /// see each pair once, in order, whichever session runs it, as the one session of realtime does.
    pub(crate) static_state: Option<Rc<Buffer>>,
    /// FH_Anchor's count per cell of its contours (`options::anchor_cell`), shared like `static_state`.
    pub(crate) anchor_count: Option<Rc<Buffer>>,
    /// FH_Anchor's hold (anchor_hold.wgsl): its count per cell, its bits and its cells' luma, shared the same way.
    pub(crate) anchor_hold: Option<(Rc<Buffer>, Rc<Buffer>, Rc<Buffer>)>,
    pub(crate) mask: Option<Rc<Buffer>>,
    /// The fast render's quarter-cell maps (`pack_maps.wgsl`): the texture and its array view.
    pub(crate) maps: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// FH_Contrail: the steps a pair starts with, after a pair that leads into it and after none.
    pub(crate) contrail: Option<(Step, Step)>,
    /// FH_Contrail learned: whether the gate is on, read when the phase's parameters are written.
    pub(crate) contrail_gate: Option<Rc<std::cell::Cell<bool>>>,
    /// The exact render of a head held at the middle: the mid plan's first step of the frame's render, after the
    /// steps that make the middle's maps.
    pub(crate) middle: Option<usize>,
}

/// The pair plan for a frame A that was the last frame B: `copies` take over the encoder steps marked in `skip`.
pub(crate) struct CarriedPair {
    pub copies: Vec<Step>,
    pub skip: Vec<bool>,
}

#[derive(Default)]
struct Weights {
    raw: HashMap<String, Rc<Buffer>>,
    gemm: HashMap<PackKey, (Rc<Buffer>, u32, u32)>,
    tap: HashMap<PackKey, (Rc<Buffer>, u32, u32, u32)>,
    wino: HashMap<PackKey, (Rc<Buffer>, u32, u32)>,
}

pub struct BuildCtx<'a> {
    pub gpu: &'a Gpu,
    pub blob: &'a Blob,
    weights: Weights,
    render_target: Option<Rc<Buffer>>,
    pub k: u32,
    pub t: f32,
    pub hs: u32,
    pub ws: u32,
    pub tune: TuneTable,
    pub uses: HashMap<String, usize>,
    pub remaining: HashMap<String, usize>, // reads still to come in the UNROLLED plan (buffer liveness)
    // by address; the Weak reserves the address so a freed buffer's address cannot pin a new one
    pub pinned: HashMap<usize, std::rc::Weak<Buffer>>,
    pub t_deps: Vec<PhaseDep>,
    pub keep_all: bool,
    pub cubic: bool,
    pub render_flags: u32,
    pub static_age: Option<(Rc<Buffer>, u32)>, // (age buffer, protecting age)
    pub age_tiles: Option<Rc<Buffer>>,
    pub keep: HashSet<String>, // tensors that outlive the pair (frame carry): never arena scratch
    pub fresh: HashSet<String>, // of those, the ones a copy fills: buffers no step has written before
    pub built: Vec<(String, usize, usize)>,
    // by name, never by buffer: an arena buffer comes back under another tensor
    zero_names: HashSet<String>,
    zero_ch: HashMap<String, (u32, u32)>, // concats of `zero_names`: the longest run of channels that are zeros
    /// Some: record conv shapes, pick fixed kernels (autotune discovery).
    pub discover: Option<Vec<ConvShape>>,
    /// FH_Contrail: the pair's motion, the state the last pair left, the still threshold
    pub contrail: Option<(Tensor, Rc<Buffer>, f32)>,
    pub contrail_gate: Option<Rc<std::cell::Cell<bool>>>,
    /// `NetOpts::contrail_gate`
    pub gated: bool,
    /// the t-dependent stage runs at the middle and the render moves its maps to the phase (render flag bit 5)
    middle: bool,
    /// the picture's short side in the network's pixels, the frame's own in a network padded below it
    lines: u32,
}

impl<'a> BuildCtx<'a> {
    pub fn new(gpu: &'a Gpu, blob: &'a Blob, k: u32, t: f32, hs: u32, ws: u32) -> BuildCtx<'a> {
        BuildCtx {
            gpu,
            blob,
            weights: Weights::default(),
            render_target: None,
            k,
            t,
            hs,
            ws,
            tune: HashMap::new(),
            uses: HashMap::new(),
            remaining: HashMap::new(),
            pinned: HashMap::new(),
            t_deps: Vec::new(),
            keep_all: std::env::var_os("FH_ALL_OUTPUTS").is_some(),
            cubic: blob.render_cubic,
            render_flags: (blob.vis4 as u32) << 4,
            static_age: None,
            age_tiles: None,
            keep: HashSet::new(),
            fresh: HashSet::new(),
            built: Vec::new(),
            zero_names: HashSet::new(),
            zero_ch: HashMap::new(),
            discover: None,
            contrail: None,
            contrail_gate: None,
            gated: false,
            middle: false,
            lines: hs,
        }
    }
    fn rebound(&mut self, name: &str) {
        self.zero_names.remove(name);
        self.zero_ch.remove(name);
    }
    pub fn pin(&mut self, t: &Tensor) {
        self.pinned.insert(Rc::as_ptr(&t.buf) as usize, Rc::downgrade(&t.buf));
    }
    pub fn is_pinned(&self, b: &Rc<Buffer>) -> bool {
        self.pinned.get(&(Rc::as_ptr(b) as usize)).is_some_and(|w| w.as_ptr() == Rc::as_ptr(b))
    }
    pub fn consume(&mut self, env: &mut HashMap<String, Tensor>, read: Vec<(String, Option<Tensor>)>) {
        for (name, t) in read {
            let left = self
                .remaining
                .get_mut(&name)
                .map(|r| {
                    *r = r.saturating_sub(1);
                    *r
                })
                .unwrap_or(0);
            let Some(t) = t else { continue };
            let pinned = self.is_pinned(&t.buf);
            if left == 0 && !pinned && env.get(&name).is_some_and(|e| Rc::ptr_eq(&e.buf, &t.buf)) {
                env.remove(&name);
            }
            if !pinned {
                self.gpu.release(t.buf);
            }
        }
    }
}

impl<'a> BuildCtx<'a> {
    pub fn wb(&mut self, name: &str) -> Rc<Buffer> {
        if let Some(b) = self.weights.raw.get(name) {
            return b.clone();
        }
        let b = self.gpu.buf(&self.blob.weight(name));
        self.weights.raw.insert(name.to_string(), b.clone());
        b
    }
    pub fn bbuf(&mut self, name: &str, cin: u32, cout: u32) -> (Rc<Buffer>, u32, u32) {
        let key = (name.to_owned(), cin, cout);
        if let Some(b) = self.weights.gemm.get(&key) {
            return b.clone();
        }
        let b = self.gpu.buildb(&self.blob.weight(name), cin, cout);
        self.weights.gemm.insert(key, b.clone());
        b
    }
    pub fn ubuf_wino(&mut self, name: &str, cin: u32, cout: u32) -> (Rc<Buffer>, u32, u32) {
        let key = (name.to_owned(), cin, cout);
        if let Some(b) = self.weights.wino.get(&key) {
            return b.clone();
        }
        let b = self.gpu.buildu_wino(&self.blob.weight(name), cin, cout);
        self.weights.wino.insert(key, b.clone());
        b
    }
    pub fn bbuf_tap(&mut self, name: &str, cin: u32, cout: u32) -> (Rc<Buffer>, u32, u32, u32) {
        let key = (name.to_owned(), cin, cout);
        if let Some(b) = self.weights.tap.get(&key) {
            return b.clone();
        }
        let b = self.gpu.buildb_tap(&self.blob.weight(name), cin, cout);
        self.weights.tap.insert(key, b.clone());
        b
    }
}

/// The env name of the convex upsampling weights that the op `op` makes from its hidden state in the pair stage: by the
/// state and the op's weights, as two ops may read one state with different weights.
fn convex_key(op: &Value) -> String {
    format!("convex:w:{}:{}", names(op, "in")[0], names(op, "w").join(","))
}

// The ops with the quarter downscale of each source (`interpolate` A or B by 0.25, antialiased) turned into copies,
// when that is the only op reading the source besides render_pix: the session then fills A and B at the quarter
// size. A copy keeps the twin structure the frame carry looks for. None when the graph reads the sources otherwise.
fn quarter_inputs(ops: &[Value]) -> Option<Vec<Value>> {
    fn readers<'a>(ops: &'a [Value], src: &str, out: &mut Vec<&'a Value>) {
        for o in ops {
            if o["op"] != "render_pix" && names(o, "in").iter().any(|n| n == src) {
                out.push(o);
            }
            if let Some(b) = o["body"].as_array() {
                readers(b, src, out);
            }
        }
    }
    let quarter = |o: &Value| {
        o["op"] == "interpolate"
            && o["scale"].as_f64() == Some(0.25)
            && o["antialias"].as_bool() == Some(true)
            && o["mode"].as_str() == Some("bilinear")
            && names(o, "in").len() == 1
    };
    for src in ["A", "B"] {
        let mut r = Vec::new();
        readers(ops, src, &mut r);
        if r.len() != 1 || !quarter(r[0]) {
            return None;
        }
    }
    Some(
        ops.iter()
            .map(|o| {
                if quarter(o) && names(o, "in").iter().all(|n| n == "A" || n == "B") {
                    serde_json::json!({"op": "copy", "in": o["in"].clone(), "out": o["out"].clone()})
                } else {
                    o.clone()
                }
            })
            .collect(),
    )
}

fn zero_residual(g: &Gpu, f: &Tensor) -> Tensor {
    Tensor { buf: g.zeroed((3 * f.h * f.w) as usize), c: 3, h: f.h, w: f.w, c0: 0, scale: 1.0 }
}

// with the in-place class (render flag bit 4) or the middle's maps (bit 5) the render reads t: its parameters follow
// the phase like mul_t's
fn render_t_dep(t_deps: &mut Vec<PhaseDep>, flags: u32, steps: &[Step]) {
    if flags & 48 == 0 {
        return;
    }
    let Some(Step::Compute { meta, .. }) = steps.first() else { return };
    let Some(pb) = meta.params_buffer.clone() else { return };
    let p0: RenderParams = bytemuck::pod_read_unaligned(&meta.params);
    t_deps.push((pb, Box::new(move |t: f32| bytemuck::bytes_of(&RenderParams { t, ..p0 }).to_vec())));
}

fn step_params(s: &Step) -> Rc<Buffer> {
    let Step::Compute { meta, .. } = s else { unreachable!("a compute step") };
    meta.params_buffer.as_ref().expect("compute_step binds params").clone()
}

/// Convex upsampling's per-cell weights: a 3x3 conv of the hidden state to 36 channels (9 neighbours x 4 sub-cells).
/// `w`: the op's weight and bias; up.w.* unless it names two.
fn convex_weights(cx: &mut BuildCtx, h: &Tensor, w: &[String]) -> OpOutput {
    let g = cx.gpu;
    let (wname, bname) = match w {
        [a, b] => (a.as_str(), b.as_str()),
        _ => ("up.w.weight", "up.w.bias"),
    };
    let ub = cx.wb(bname);
    if !g.coop && std::env::var_os("FH_NAIVE").is_some() {
        let uw = cx.wb(wname);
        let raw = ConvArgs {
            x: h,
            weights: &uw,
            bias: &ub,
            slope: &ub,
            cin: h.c,
            cout: 36,
            kp: 0,
            np: 0,
            cinp: 0,
            stride: 1,
        };
        return g.conv(&raw, 0);
    }
    let ones = g.ones.clone();
    cx.conv_pick(
        &ConvOp { x: h, weight: wname, bias: &ub, slope: &ones, cin: h.c, cout: 36, stride: 1, zero: (0, 0) },
        None,
    )
}

// while alive, a sized output gets a never-written buffer; unsized, the arena hands out nothing
struct FreshOutput<'a> {
    gpu: &'a Gpu,
    held: Vec<Rc<Buffer>>,
}
impl<'a> FreshOutput<'a> {
    fn new(gpu: &'a Gpu, bytes: Option<u64>) -> Self {
        gpu.fresh_bytes.set(bytes);
        let held = match bytes {
            Some(_) => Vec::new(),
            None => gpu.arena.borrow_mut().as_mut().map(std::mem::take).unwrap_or_default(),
        };
        FreshOutput { gpu, held }
    }
}
impl Drop for FreshOutput<'_> {
    fn drop(&mut self) {
        self.gpu.fresh_bytes.set(None);
        if let Some(free) = self.gpu.arena.borrow_mut().as_mut() {
            free.append(&mut self.held);
        }
    }
}
fn output_elements(op: &Value, env: &HashMap<String, Tensor>, cx: &BuildCtx) -> Option<u32> {
    let x = env.get(names(op, "in").first()?)?;
    match op["op"].as_str()? {
        "interpolate" if op["size"].as_str() == Some("HW") => Some(x.c * cx.hs * cx.ws),
        "interpolate" => {
            let s = op["scale"].as_f64()? as f32;
            Some(x.c * (x.h as f32 * s).floor() as u32 * (x.w as f32 * s).floor() as u32)
        }
        "conv" | "conv2d" => {
            let stride = op["stride"].as_u64().unwrap_or(1) as u32;
            Some(cx.blob.shape(names(op, "w").first()?)[0] as u32 * ((x.h - 1) / stride + 1) * ((x.w - 1) / stride + 1))
        }
        "avgpool" => {
            let k = op["k"].as_u64()? as u32;
            Some(x.c * (x.h / k) * (x.w / k))
        }
        _ => None,
    }
}

pub fn build(ops: &[Value], env: &mut HashMap<String, Tensor>, plan: &mut Vec<Step>, cx: &mut BuildCtx) {
    if cx.uses.is_empty() {
        count_uses(ops, &mut cx.uses);
    }
    if cx.remaining.is_empty() {
        // top-level call: the caller's tensors (graph inputs) are never released
        count_uses_unrolled(ops, cx.k, &mut cx.remaining);
        for v in env.values() {
            cx.pin(v);
        }
    }
    let mut i = 0usize;
    while i < ops.len() {
        cx.gpu.release_scratch(); // the previous op's kernel scratch is dead once its steps are recorded
        let op = &ops[i];
        i += 1;
        let first = plan.len();
        let name = op["op"].as_str().expect("graph::validate checked the name");
        let ins = names(op, "in");
        let outs = names(op, "out");
        let g = cx.gpu;
        for o in &outs {
            cx.rebound(o);
        }
        // a tensor that outlives the pair is filled by a copy at the start of the next one, so its buffer must never
        // have been an earlier step's scratch; its twin gets an own-size buffer too, so it pins no large scratch
        let kept = |o: &Value| names(o, "out").iter().any(|n| cx.keep.contains(n));
        let outlives =
            !cx.keep.is_empty() && (kept(op) || ops.get(i).is_some_and(|next| next["op"] == "add" && kept(next)));
        let _fresh =
            outlives.then(|| FreshOutput::new(g, output_elements(op, env, cx).map(|n| n as u64 * g.esize() as u64)));
        // what this op reads, captured before it runs (a carry op may rebind one of these names to its own output)
        let read: Vec<(String, Option<Tensor>)> = ins.iter().map(|n| (n.clone(), env.get(n).cloned())).collect();
        if name != "repeat"
            && name != "render_pix"
            && !cx.keep_all
            && !outs.is_empty()
            && outs.iter().all(|o| cx.uses.get(o).copied().unwrap_or(0) == 0)
        {
            cx.consume(env, read);
            continue;
        }
        let t = |env: &HashMap<String, Tensor>, i: usize| env[&ins[i]].clone();
        let mat = |x: Tensor, plan: &mut Vec<Step>| -> Tensor {
            let (y, s) = g.mat(&x);
            plan.extend(s);
            y
        };
        // oracle outputs stay readable after the run; constants (zeros, the FiLM vector) are written once and must
        // never become scratch, or a replayed plan reads stale data as "zeros"
        let pin_out =
            cx.keep_all || op["output"].as_bool() == Some(true) || matches!(name, "zeros" | "zeros_like" | "film_mlp");
        let (res, steps): OpOutput = match name {
            "repeat" => {
                let body: Vec<Value> = op["body"].as_array().expect("graph::validate checked the body").clone();
                for _ in 0..crate::model::graph::repeat_times(op, cx.k) {
                    build(&body, env, plan, cx);
                }
                continue;
            }
            "interpolate" => {
                let x = t(env, 0);
                let (oh, ow) = if op["size"].as_str() == Some("HW") {
                    (cx.hs, cx.ws)
                } else {
                    let s = op["scale"].as_f64().expect("graph::validate checked the attribute") as f32;
                    ((x.h as f32 * s).floor() as u32, (x.w as f32 * s).floor() as u32)
                };
                g.interp(&x, oh, ow, op["antialias"].as_bool().unwrap_or(false))
            }
            "conv" | "conv2d" => {
                let w = names(op, "w");
                let act = (name == "conv") as u32;
                let sh = cx.blob.shape(&w[0]);
                let cout = sh[0] as u32;
                let cin = sh[1] as u32;
                let stride = op["stride"].as_u64().unwrap_or(1) as u32;
                let bias = cx.wb(&w[1]);
                let slope = if act == 1 { cx.wb(&w[2]) } else { g.ones.clone() };
                let zero = cx.zero_ch.get(&ins[0]).copied().filter(|_| env[&ins[0]].is_plain()).unwrap_or((0, 0));
                let x = mat(t(env, 0), plan);
                // peephole: conv -> add(conv_out, Y), conv_out read once, Y plain and same shape => fused residual
                let (hout, wout) = ((x.h + 2 - 3) / stride + 1, (x.w + 2 - 3) / stride + 1);
                let mut resid: Option<Tensor> = None;
                let mut fused_name: Option<String> = None;
                if i < ops.len() && ops[i]["op"] == "add" && cx.uses.get(&outs[0]).copied().unwrap_or(0) == 1 {
                    let ai = names(&ops[i], "in");
                    if ai.len() == 2 && (ai[0] == outs[0] || ai[1] == outs[0]) {
                        let other = if ai[0] == outs[0] { &ai[1] } else { &ai[0] };
                        if let Some(o) = env.get(other) {
                            if o.is_plain() && o.c == cout && o.h == hout && o.w == wout {
                                resid = Some(o.clone());
                                fused_name = Some(names(&ops[i], "out")[0].clone());
                            }
                        }
                    }
                }
                if let Some(fname) = fused_name {
                    let op = ConvOp { x: &x, weight: &w[0], bias: &bias, slope: &slope, cin, cout, stride, zero };
                    let (y, s) = cx.conv_pick(&op, resid.as_ref());
                    cx.rebound(&fname);
                    let add_read: Vec<(String, Option<Tensor>)> =
                        names(&ops[i], "in").iter().map(|n| (n.clone(), env.get(n).cloned())).collect();
                    plan.extend(s);
                    if pin_out || ops[i]["output"].as_bool() == Some(true) || cx.keep.contains(&fname) {
                        cx.pin(&y);
                    }
                    cx.built.push((fname.clone(), first, plan.len()));
                    env.insert(fname, y);
                    cx.consume(env, read);
                    cx.consume(env, add_read);
                    i += 1;
                    continue;
                }
                if !g.coop && std::env::var_os("FH_NAIVE").is_some() {
                    let wt = cx.wb(&w[0]);
                    let raw = ConvArgs {
                        x: &x,
                        weights: &wt,
                        bias: &bias,
                        slope: &slope,
                        cin,
                        cout,
                        kp: 0,
                        np: 0,
                        cinp: 0,
                        stride,
                    };
                    g.conv(&raw, act)
                } else {
                    let op = ConvOp { x: &x, weight: &w[0], bias: &bias, slope: &slope, cin, cout, stride, zero };
                    cx.conv_pick(&op, None)
                }
            }
            "avgpool" => {
                let x = mat(t(env, 0), plan);
                g.avgpool(&x, op["k"].as_u64().expect("graph::validate checked the attribute") as u32)
            }
            "warp" => g.warp(&t(env, 0), &t(env, 1)),
            "concat" => {
                let ts: Vec<Tensor> = ins.iter().map(|k| env[k].clone()).collect();
                let (mut c0, mut run, mut best) = (0u32, (0u32, 0u32), (0u32, 0u32));
                for (k, x) in ins.iter().zip(&ts) {
                    run = if cx.zero_names.contains(k) {
                        (if run.1 == c0 { run.0 } else { c0 }, c0 + x.c)
                    } else {
                        (0, 0)
                    };
                    if run.1 - run.0 > best.1 - best.0 {
                        best = run;
                    }
                    c0 += x.c;
                }
                if best.1 > best.0 {
                    cx.zero_ch.insert(outs[0].clone(), best);
                }
                g.concat(&ts)
            }
            "slice" => g.slice(
                &t(env, 0),
                op["a"].as_u64().expect("graph::validate checked the attribute") as u32,
                op["b"].as_u64().expect("graph::validate checked the attribute") as u32,
            ),
            "scale" => {
                (t(env, 0).scaled(op["factor"].as_f64().expect("graph::validate checked the attribute") as f32), vec![])
            }
            // the head reads the pair's motion as at t = 0.5, factor 1; such a graph scales to the phase after it, or
            // the exact render does (`middle`)
            "mul_t" if op["phase"] == "middle" || cx.middle => (t(env, 0), vec![]),
            "mul_t" => {
                // materialized (not a view) so that t lives in one rewritable uniform: `set_t` retargets the plan
                let fwd = op["mode"].as_str() == Some("fwd");
                let f = if fwd { 2.0 * cx.t } else { 2.0 * (1.0 - cx.t) };
                let x = t(env, 0);
                let r = g.unary(&x, 0, f, 0.0);
                let Step::Compute { meta, .. } = &r.1[0] else { unreachable!("unary step") };
                let pb = meta.params_buffer.as_ref().expect("unary bind").clone();
                let p0 = UnaryParams { c: x.c, h: x.h, w: x.w, op: 0, a: f, b: 0.0, c0: x.c0, scale: x.scale };
                cx.t_deps.push((
                    pb,
                    Box::new(move |t: f32| {
                        let mut p = p0;
                        p.a = if fwd { 2.0 * t } else { 2.0 * (1.0 - t) };
                        bytemuck::bytes_of(&p).to_vec()
                    }),
                ));
                r
            }
            "gmatch" => {
                let (fa, fb) = (mat(t(env, 0), plan), mat(t(env, 1), plan));
                let s = cx.blob.weight(&names(op, "w")[0])[0].exp();
                g.gmatch(&fa, &fb, s)
            }
            "fill_t" => {
                let x = Tensor { c: 1, ..t(env, 0) };
                match op["value"].as_f64() {
                    Some(v) => g.unary(&x, 4, 0.0, v as f32),
                    None if cx.contrail.as_ref().is_some_and(|(f, ..)| (f.h, f.w) == (x.h, x.w)) => {
                        let (flow, state, thr) = cx.contrail.clone().expect("checked");
                        let (out, steps, p0) = g.contrail_tau(&flow, &state, thr, cx.t);
                        let Step::Compute { meta, .. } = &steps[1] else { unreachable!("contrail_tau step") };
                        let pb = meta.params_buffer.as_ref().expect("compute_step binds params").clone();
                        cx.t_deps.push((pb, Box::new(move |t: f32| bytemuck::bytes_of(&p0.at(t)).to_vec())));
                        (out, steps)
                    }
                    None => {
                        let r = g.unary(&x, 4, 0.0, cx.t);
                        let Step::Compute { meta, .. } = &r.1[0] else { unreachable!("unary step") };
                        let pb = meta.params_buffer.as_ref().expect("unary bind").clone();
                        let p0 = UnaryParams { c: 1, h: x.h, w: x.w, op: 4, a: 0.0, b: cx.t, c0: x.c0, scale: x.scale };
                        cx.t_deps.push((
                            pb,
                            Box::new(move |t: f32| bytemuck::bytes_of(&UnaryParams { b: t, ..p0 }).to_vec()),
                        ));
                        r
                    }
                }
            }
            "contrail_feats" => {
                let flow = t(env, 0);
                match cx.contrail.clone().filter(|(f, ..)| (f.h, f.w) == (flow.h, flow.w)) {
                    Some((_, state, thr)) => g.contrail_feats(&flow, &state, thr, cx.lines),
                    None => g.zeros(12, flow.h, flow.w),
                }
            }
            "contrail_plane" => {
                let k = t(env, 0);
                let middle = op["phase"] == "middle";
                let at = move |t: f32| if middle { 0.5 } else { t };
                let flow = cx.contrail.as_ref().filter(|(f, ..)| (f.h, f.w) == (k.h, k.w)).map(|(f, ..)| f.clone());
                if let Some(flow) = flow {
                    // CONTRAIL_GATE_PX in the network's pixels: the picture's short side is cx.lines of them
                    let px = cx.lines as f32 / crate::ops::contrail::CONTRAIL_LEARNED_LINES as f32;
                    let (out, steps, dep): (_, Vec<Step>, PhaseDep) = if cx.gated {
                        let (lo, hi) = crate::ops::contrail::CONTRAIL_GATE_PX;
                        let on = cx.contrail_gate.get_or_insert_with(|| Rc::new(std::cell::Cell::new(false))).clone();
                        let (lo, hi) = (lo * px, hi * px);
                        // gate off: the fade starts past any motion, so the bend stays in full everywhere
                        let gate = move || if on.get() { (lo, hi) } else { (1e9, 1e9) };
                        let (glo, ghi) = gate();
                        let (out, steps, p0) = g.contrail_plane_gated(&k, &flow, glo, ghi, at(cx.t));
                        let pb = step_params(&steps[0]);
                        // the dependency stays for a plane held at the middle: the gate's bounds change with it
                        let set = move |t: f32| {
                            let (lo, hi) = gate();
                            bytemuck::bytes_of(&crate::ops::contrail::ContrailGateParams { lo, hi, ..p0.at(at(t)) })
                                .to_vec()
                        };
                        (out, steps, (pb, Box::new(set)))
                    } else {
                        let (out, steps, p0) = g.contrail_plane(&k, at(cx.t));
                        let pb = step_params(&steps[0]);
                        (out, steps, (pb, Box::new(move |t: f32| bytemuck::bytes_of(&p0.at(at(t))).to_vec())))
                    };
                    cx.t_deps.push(dep);
                    (out, steps)
                } else {
                    let x = Tensor { c: 1, c0: 0, ..k };
                    let r = g.unary(&x, 4, 0.0, at(cx.t));
                    if !middle {
                        let Step::Compute { meta, .. } = &r.1[0] else { unreachable!("unary step") };
                        let pb = meta.params_buffer.as_ref().expect("unary bind").clone();
                        let p0 = UnaryParams { c: 1, h: x.h, w: x.w, op: 4, a: 0.0, b: cx.t, c0: x.c0, scale: x.scale };
                        cx.t_deps.push((
                            pb,
                            Box::new(move |t: f32| bytemuck::bytes_of(&UnaryParams { b: t, ..p0 }).to_vec()),
                        ));
                    }
                    r
                }
            }
            "neg" => (t(env, 0).scaled(-1.0), vec![]),
            "add" => g.binary(&t(env, 0), &t(env, 1), 0),
            "mul" => g.binary(&t(env, 0), &t(env, 1), 1),
            "zeros" => {
                let r = t(env, 0);
                g.zeros(op["ch"].as_u64().expect("graph::validate checked the attribute") as u32, r.h, r.w)
            }
            "zeros_like" => {
                let r = t(env, 0);
                g.zeros(r.c, r.h, r.w)
            }
            "copy" => (t(env, 0), vec![]),
            "luma" => g.luma(&t(env, 0), false),
            "luma_grad" => {
                let x = mat(t(env, 0), plan);
                g.luma(&x, true)
            }
            "sad_volume" => {
                let (a, b) = (mat(t(env, 0), plan), mat(t(env, 1), plan));
                g.sad(&a, &b, op["radius"].as_u64().expect("graph::validate checked the attribute") as u32)
            }
            "affine_out" => g.unary(&t(env, 0), 2, 0.0, 0.0),
            "clamp" => g.unary(
                &t(env, 0),
                1,
                op["lo"].as_f64().expect("graph::validate checked the attribute") as f32,
                op["hi"].as_f64().expect("graph::validate checked the attribute") as f32,
            ),
            "film_mlp" => {
                let (w1, b1) = (cx.blob.weight("film.film.0.weight"), cx.blob.weight("film.film.0.bias"));
                let (w2, b2) = (cx.blob.weight("film.film.2.weight"), cx.blob.weight("film.film.2.bias"));
                let mlp = move |t: f32| -> Vec<f32> {
                    let hv: Vec<f32> = (0..64).map(|i| (w1[i] * t + b1[i]).max(0.0)).collect();
                    (0..b2.len()).map(|o| b2[o] + (0..64).map(|i| w2[o * 64 + i] * hv[i]).sum::<f32>()).collect()
                };
                let gvec = mlp(cx.t);
                let n = gvec.len() as u32;
                let buf = g.buf(&gvec);
                let f32m = g.f32_mode;
                cx.t_deps.push((
                    buf.clone(),
                    Box::new(move |t: f32| {
                        mlp(t)
                            .iter()
                            .flat_map(|&x| {
                                if f32m {
                                    x.to_le_bytes().to_vec()
                                } else {
                                    half::f16::from_f32(x).to_bits().to_le_bytes().to_vec()
                                }
                            })
                            .collect()
                    }),
                ));
                (Tensor { buf, c: n, h: 1, w: 1, c0: 0, scale: 1.0 }, vec![])
            }
            "film_modulate" => {
                let (h, gv) = (mat(t(env, 0), plan), mat(t(env, 1), plan));
                g.film(&h, &gv)
            }
            "render_pix" => {
                let (a, b) = (mat(t(env, 0), plan), mat(t(env, 1), plan));
                let (ftq, vtq) = (t(env, 2), t(env, 3));
                // zeros where nothing made the residual: refine off, or a render without one (FlyHighFG2)
                let rt = if ins.len() > 4 && env.contains_key(&ins[4]) {
                    mat(t(env, 4), plan)
                } else {
                    zero_residual(g, &ftq)
                };
                let r = g.render_ex_to(
                    &RenderInputs { a: &a, b: &b, flow: &ftq, vis: &vtq, residual: &rt },
                    &RenderOpts {
                        fsx: ftq.scale,
                        fsy: ftq.scale,
                        cubic: cx.cubic,
                        flags: cx.render_flags,
                        static_age: cx.static_age.as_ref().map(|(b, n)| (&**b, *n)),
                        age_tiles: cx.age_tiles.as_deref(),
                        t: cx.t,
                    },
                    cx.render_target.as_ref().filter(|_| outs[0] == "render"),
                );
                render_t_dep(&mut cx.t_deps, cx.render_flags, &r.1);
                r
            }
            "convex_upsample" => {
                // the pair stage made the weights already where the hidden state came from it
                let (wt36, mut s1, x) = match env.get(&convex_key(op)).cloned() {
                    Some(w) => (w, Vec::new(), mat(t(env, 1), plan)),
                    None => {
                        let (h, x) = (mat(t(env, 0), plan), mat(t(env, 1), plan));
                        let (w, s) = convex_weights(cx, &h, &names(op, "w"));
                        (w, s, x)
                    }
                };
                let (o, s2) = g.convex(&wt36, &x);
                s1.extend(s2);
                (o, s1)
            }
            "blend_weights" => {
                // peephole: blend_weights -> (bwA, bwB), then X * bwA + Y * bwB, each read once => one blendmix
                let fused = if i + 3 <= ops.len() {
                    let (m1, m2, ad) = (&ops[i], &ops[i + 1], &ops[i + 2]);
                    let (i1, i2, ia) = (names(m1, "in"), names(m2, "in"), names(ad, "in"));
                    let (o1, o2) = (names(m1, "out"), names(m2, "out"));
                    let only = |n: &str| cx.uses.get(n).copied().unwrap_or(0) == 1;
                    if m1["op"] == "mul"
                        && m2["op"] == "mul"
                        && ad["op"] == "add"
                        && i1.len() == 2
                        && i2.len() == 2
                        && ia.len() == 2
                        && i1[1] == outs[0]
                        && i2[1] == outs[1]
                        && ia[0] == o1[0]
                        && ia[1] == o2[0]
                        && only(&outs[0])
                        && only(&outs[1])
                        && only(&o1[0])
                        && only(&o2[0])
                    {
                        let fused_read: Vec<(String, Option<Tensor>)> =
                            [&i1[0], &i2[0]].iter().map(|n| ((*n).clone(), env.get(*n).cloned())).collect();
                        let (wa, wb) = (mat(env[&i1[0]].clone(), plan), mat(env[&i2[0]].clone(), plan));
                        let (o, s) = g.blendmix(&wa, &wb, &t(env, 0));
                        plan.extend(s);
                        if ad["output"].as_bool() == Some(true) {
                            cx.pin(&o);
                        }
                        cx.rebound(&names(ad, "out")[0]);
                        env.insert(names(ad, "out")[0].clone(), o);
                        cx.consume(env, fused_read);
                        i += 3;
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if fused {
                    cx.consume(env, read);
                    continue;
                }
                let (bw, s) = g.blend(&t(env, 0));
                if pin_out {
                    cx.pin(&bw);
                }
                env.insert(outs[0].clone(), bw.view(0, 1));
                env.insert(outs[1].clone(), bw.view(1, 2));
                plan.extend(s);
                cx.consume(env, read);
                continue;
            }
            other => unreachable!("graph::validate refuses op {other}"),
        };
        plan.extend(steps);
        if pin_out || cx.keep.contains(&outs[0]) {
            cx.pin(&res);
        }
        cx.built.push((outs[0].clone(), first, plan.len()));
        if matches!(name, "zeros" | "zeros_like") {
            cx.zero_names.insert(outs[0].clone());
        }
        env.insert(outs[0].clone(), res);
        cx.consume(env, read);
    }
    cx.gpu.release_scratch();
}

#[allow(clippy::too_many_arguments)]
pub fn build_network(
    gpu: &Gpu,
    blob: &Blob,
    ops: &[Value],
    a: &Tensor,
    b: &Tensor,
    k: u32,
    t: f32,
    iw: u32,
    ih: u32,
    plan: &mut Vec<Step>,
    tune: Option<&TuneTable>,
    net: &NetOpts,
) -> (Tensor, HashMap<String, Tensor>) {
    let (r, env, _deps) = build_network_ex(gpu, blob, ops, a, b, k, t, iw, ih, plan, None, tune, net);
    (r, env)
}
// `plan_mid`: the per-frame stage, re-run per t after `set_t` rewrites the returned buffers
#[allow(clippy::too_many_arguments)]
pub fn build_network_ex(
    gpu: &Gpu,
    blob: &Blob,
    ops: &[Value],
    a: &Tensor,
    b: &Tensor,
    k: u32,
    t: f32,
    iw: u32,
    ih: u32,
    plan: &mut Vec<Step>,
    plan_mid: Option<&mut Vec<Step>>,
    tune: Option<&TuneTable>,
    net: &NetOpts,
) -> (Tensor, HashMap<String, Tensor>, Vec<PhaseDep>) {
    build_network_with(gpu, blob, ops, a, b, k, t, iw, ih, plan, plan_mid, tune, net, &mut PlanResources::default())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_network_with(
    gpu: &Gpu,
    blob: &Blob,
    ops: &[Value],
    a: &Tensor,
    b: &Tensor,
    k: u32,
    t: f32,
    iw: u32,
    ih: u32,
    plan: &mut Vec<Step>,
    plan_mid: Option<&mut Vec<Step>>,
    tune: Option<&TuneTable>,
    net: &NetOpts,
    resources: &mut PlanResources,
) -> (Tensor, HashMap<String, Tensor>, Vec<PhaseDep>) {
    let (hp, wp) = (a.h, a.w);
    let (ihp, iwp) = (ih.div_ceil(32) * 32, iw.div_ceil(32) * 32);
    let internal = (iwp, ihp) != (wp, hp);
    // cascade: as many of the requested levels as the network size divides into (the coarsest level needs /16)
    // past 11 levels the coarsest one would need more than the 16384 lines of the largest texture
    let mut levels = net.cascade.clamp(1, 11);
    while levels > 1 && (ihp % (16 << (levels - 1)) != 0 || iwp % (16 << (levels - 1)) != 0) {
        levels -= 1;
    }
    let cascaded = (levels > 1).then(|| crate::model::graph::cascade(ops, levels, &net.cascade_iters)).flatten();
    let ops: &[Value] = cascaded.as_deref().unwrap_or(ops);
    // fast render: the session downscales the sources itself, straight to the encoder's quarter when nothing else
    // reads the network-size image (the two antialiased downscales as one filter; FH_TEX_DOWN_TWO=1 keeps the two).
    // Repair (GMHS) reads that image.
    let quarter = (net.fast_render && internal && net.repair == 0 && std::env::var_os("FH_TEX_DOWN_TWO").is_none())
        .then(|| quarter_inputs(ops))
        .flatten();
    let ops: &[Value] = quarter.as_deref().unwrap_or(ops);
    let arena_was = if std::env::var_os("FH_NO_ARENA").is_some() {
        gpu.arena.borrow_mut().take()
    } else {
        gpu.arena.borrow_mut().replace(Vec::new())
    };
    // stale ids (addresses reused by later buffers) would let non-arena buffers into the free list
    gpu.arena_ids.borrow_mut().clear();
    gpu.reused.borrow_mut().clear();
    let workspace_was = gpu.workspace.replace(resources.workspace.take());
    let mut env: HashMap<String, Tensor> = HashMap::new();
    let mut cx = BuildCtx::new(gpu, blob, k, t, ihp, iwp);
    // a network at the frame's own size runs on the frame padded below it, not stretched; the lines are the short
    // side's, as a portrait frame is a landscape picture turned
    cx.lines = if internal { ihp.min(iwp) } else { ih.min(hp).min(iw.min(wp)) };
    cx.weights = std::mem::take(&mut resources.weights);
    cx.render_target = resources.render.clone();
    cx.cubic = net.cubic;
    cx.render_flags = net.render_flags();
    cx.pin(a);
    cx.pin(b);
    let fast = net.fast_render && internal;
    let static_frames = net.protecting_age();
    let static_p = StaticParams::new(net, wp, hp, wp, hp);
    let half = net.static_half && net.fast_render && !net.protection_mask;
    let (swp, shp) = if half { (wp / 2, hp / 2) } else { (wp, hp) };
    // it persists across pairs: a zeroed buffer outside the arena
    let static_age = net.protects().then(|| gpu.frame_state((swp * shp) as usize));
    // counters of unchanged pairs and of moving surroundings; keep_static_age_tex.wgsl packs both in one plane
    let planes = if net.fast_render { 2 } else { 3 };
    let tile_locks = swp.div_ceil(8) * shp.div_ceil(8);
    let static_state = static_age.as_ref().map(|_| {
        resources
            .static_state
            .get_or_insert_with(|| gpu.frame_state((planes * swp * shp + tile_locks) as usize))
            .clone()
    });
    if let Some(st) = &static_state {
        env.insert("static:state".into(), Tensor { buf: st.clone(), c: planes, h: shp, w: swp, c0: 0, scale: 1.0 });
    }
    let mask =
        net.protection_mask.then(|| resources.mask.get_or_insert_with(|| gpu.frame_state((wp * hp) as usize)).clone());
    if let Some(m) = &mask {
        env.insert("mask".into(), Tensor { buf: m.clone(), c: 1, h: hp, w: wp, c0: 0, scale: 1.0 });
    }
    cx.static_age = static_age.clone().map(|b| (b, static_frames));
    if let (Some(age), false) = (&static_age, net.fast_render) {
        let (tw, th) = (static_p.w.div_ceil(8), static_p.h.div_ceil(8));
        let (changed, near) = (gpu.frame_state((tw * th) as usize), gpu.frame_state((tw * th) as usize));
        let pix = gpu.frame_state((static_p.w * static_p.h) as usize);
        let own = gpu.frame_state((wp.div_ceil(8) * hp.div_ceil(8)) as usize);
        let tile_groups = workgroups_2d(static_p.w, static_p.h, 1);
        plan.push(gpu.compute_step_ex(
            "keep_static_change",
            &[&a.buf, &b.buf],
            bytemuck::bytes_of(&static_p),
            &changed,
            &[&pix],
            tile_groups,
        ));
        let near_p = [tw, th, 0, 0];
        let near_groups = workgroups_2d(tw, th, 1);
        plan.push(gpu.compute_step("keep_static_near", &[&changed], bytemuck::cast_slice(&near_p), &near, near_groups));
        plan.push(gpu.compute_step_ex(
            "keep_static_age",
            &[&a.buf, &b.buf],
            bytemuck::bytes_of(&static_p),
            age,
            &[
                mask.as_deref().unwrap_or(&gpu.zero),
                static_state.as_deref().expect("state beside the age"),
                &near,
                &pix,
                &own,
            ],
            workgroups_2d(wp, hp, 1),
        ));
        let state = static_state.as_deref().expect("state beside the age");
        let lock_p = StaticParams { planes, ..static_p };
        plan.push(gpu.compute_step_ex(
            "keep_static_lock",
            &[state],
            bytemuck::bytes_of(&lock_p),
            age,
            // the bits of the fast path's mask: none here
            &[&own, &gpu.frame_state(1)],
            // four 8 x 8 tiles a workgroup (keep_static_lock.wgsl)
            (wp.div_ceil(32), hp.div_ceil(8), 1),
        ));
        let (th, tw) = (hp / 8, wp / 8);
        let tiles = gpu.frame_state((th * tw) as usize);
        let p = [wp, hp, wp, tw, th, 0, 0, 0];
        plan.push(gpu.compute_step("age_tiles", &[&own], bytemuck::cast_slice(&p), &tiles, workgroups_2d(tw, th, 1)));
        cx.age_tiles = Some(tiles);
    }
    // fast render: tex_down fills the inputs from the source textures, so a / b are never used
    if fast {
        let (dh, dw) = if quarter.is_some() { (ihp / 4, iwp / 4) } else { (ihp, iwp) };
        let ai = Tensor { buf: gpu.alloc((3 * dh * dw) as usize), c: 3, h: dh, w: dw, c0: 0, scale: 1.0 };
        let bi = Tensor { buf: gpu.alloc((3 * dh * dw) as usize), c: 3, h: dh, w: dw, c0: 0, scale: 1.0 };
        cx.pin(&ai);
        cx.pin(&bi);
        env.insert("fast:ai".into(), ai.clone());
        env.insert("fast:bi".into(), bi.clone());
        env.insert("A".into(), ai);
        env.insert("B".into(), bi);
    } else if internal {
        let (ai, sa) = gpu.interp(a, ihp, iwp, true);
        let (bi, sb) = gpu.interp(b, ihp, iwp, true);
        plan.extend(sa);
        plan.extend(sb);
        env.insert("A".into(), ai);
        env.insert("B".into(), bi);
    } else {
        env.insert("A".into(), a.clone());
        env.insert("B".into(), b.clone());
    }
    match tune {
        Some(tn) => cx.tune = tn.clone(),
        None => cx.tune = gpu.tune.borrow().clone(),
    }
    count_uses(ops, &mut cx.uses); // over the FULL graph, so render_pix's inputs are not treated as dead outputs
    count_uses_unrolled(ops, k, &mut cx.remaining);
    // a head held at the middle on the exact render: the t-dependent stage stays there and the render moves its maps to
    // the phase, as the fast render's linear_t; nearest-source regions read the phase's own motion
    cx.middle = plan_mid.is_some() && !net.fast_render && !net.near && ops.iter().any(|o| o["phase"] == "middle");
    if cx.middle {
        cx.render_flags |= 32;
    }
    // the graph's own render_pix is the last op; in internal mode, and for the middle's maps, a full-resolution render
    // replaces it
    let rend = ops.iter().rposition(|o| o["op"] == "render_pix");
    let (body, rop) = match (internal || net.fast_render || cx.middle, rend) {
        (true, Some(i)) => (&ops[..i], Some(&ops[i])),
        _ => (ops, None),
    };
    let ms = mid_start(body);

    // frame carry needs a private arena (a shared workspace hands one buffer to several sessions)
    // and inputs the session fills itself, so that frame A's input step is its own to leave out
    let private = gpu.workspace.borrow().is_none() && std::env::var_os("FH_NO_CARRY").is_none();
    let carry = (fast && plan_mid.is_some() && private)
        .then(|| crate::model::graph::frame_carry(&body[..ms], body[ms..].iter().chain(rop)));
    if let Some(c) = &carry {
        cx.keep = c.pairs.iter().flat_map(|(a, b)| [a.clone(), b.clone()]).collect();
        cx.fresh = c.pairs.iter().map(|(a, _)| a.clone()).collect();
    }
    build(&body[..ms], &mut env, plan, &mut cx);
    let phase_plane = body[ms..]
        .iter()
        .any(|o| (o["op"] == "fill_t" && o["value"].as_str() == Some("t")) || o["op"] == "contrail_plane");
    if net.contrail && plan_mid.is_some() && phase_plane {
        match env.get("flow").filter(|f| f.c == 4).cloned() {
            Some(flow) => {
                let state = gpu.contrail_state(&flow);
                // still under 2 px of the frame's motion, as |d|^2 in the network's pixels
                let s = iwp as f32 / wp as f32;
                let still = 4.0 * s * s;
                cx.contrail = Some((flow.clone(), state.clone(), still));
                cx.gated = net.contrail_gate;
                resources.contrail =
                    Some((gpu.contrail_save(&flow, &state, true), gpu.contrail_save(&flow, &state, false)));
                plan.push(gpu.contrail_cadence(&flow, &state, still));
            }
            None => eprintln!("contrail: no four-plane pair motion `flow` in the graph env; left out"),
        }
    }
    resources.carry = carry.and_then(|c| {
        let mut copies = Vec::new();
        let mut seen = HashSet::new();
        for (a, b) in &c.pairs {
            let (ta, tb) = (env.get(a)?, env.get(b)?);
            let size = (ta.n() * gpu.esize()) as u64;
            let same = (ta.c, ta.h, ta.w) == (tb.c, tb.h, tb.w) && ta.is_plain() && tb.is_plain();
            let written_before = gpu.reused.borrow().contains(&(Rc::as_ptr(&ta.buf) as usize));
            if !same || !size.is_multiple_of(4) || Rc::ptr_eq(&ta.buf, &tb.buf) || written_before {
                return None;
            }
            if seen.insert(Rc::as_ptr(&ta.buf)) {
                copies.push(Step::Copy { src: tb.buf.clone(), so: 0, dst: ta.buf.clone(), dof: 0, size });
            }
        }
        let mut skip = vec![false; plan.len()];
        for (_, first, end) in cx.built.iter().filter(|(n, ..)| c.skip.contains(n)) {
            skip[*first..*end].fill(true);
        }
        Some(CarriedPair { copies, skip })
    });
    if net.repair > 0 {
        // `flow` may be gone from env by now; its buffer lives on in the `flowf` view
        let f = env.get("flow").cloned().or_else(|| {
            env.get("flowf").map(|v| Tensor { buf: v.buf.clone(), c: 4, h: v.h, w: v.w, c0: 0, scale: 1.0 })
        });
        match (f, env.get("A"), env.get("B")) {
            (Some(f), Some(ai), Some(bi)) if f.is_plain() => {
                let (st, kept) = gmhs::gm_steps(gpu, ai, bi, &f, wp, net.repair, net.keep_maps);
                plan.extend(st);
                // cadence smoothing reads the maps after the pair
                if let Some(m) = kept {
                    cx.pin(&m);
                    env.insert("gm_maps".into(), m);
                }
            }
            _ => eprintln!("gmhs: pair flow not found in the graph env (keys: {:?}); stage skipped", {
                let mut k: Vec<&String> = env.keys().collect();
                k.sort();
                k
            }),
        }
    }
    // at the frame's own size the hold alone: the dense contours there also held still background beside small moving
    // objects, which then left a band of it along their edges
    if net.anchors() && (fast || net.anchor_hold) {
        // `flow` may be gone from env by now, as for the repair above
        let f = env.get("flow").cloned().or_else(|| {
            env.get("flowf").map(|v| Tensor { buf: v.buf.clone(), c: 4, h: v.h, w: v.w, c0: 0, scale: 1.0 })
        });
        match f.filter(|f| f.c == 4) {
            Some(f) => {
                let motion = gpu.frame_state((2 * f.h * f.w) as usize);
                let p = AnchorMotionParams {
                    h: f.h,
                    w: f.w,
                    c0: f.c0,
                    // 20 pixels of a 1080-line frame
                    step: (20.0 * crate::options::anchor_scale(hp) * f.w as f32 / wp as f32).round().max(1.0) as i32,
                    sx: f.scale * wp as f32 / iwp as f32,
                    sy: f.scale * hp as f32 / ihp as f32,
                    _a: 0,
                    _b: 0,
                };
                let groups = workgroups_2d(f.w, f.h, 1);
                plan.push(gpu.compute_step("anchor_motion", &[&*f.buf], bytemuck::bytes_of(&p), &motion, groups));
                env.insert("anchor:motion".into(), Tensor { buf: motion, c: 2, h: f.h, w: f.w, c0: 0, scale: 1.0 });
                if fast {
                    // as many cells as a frame of the fewest lines these pad to has
                    let c = crate::options::anchor_cell(hp - 31);
                    let (ch, cw) = ((hp as f32 / c).ceil() as u32, (wp as f32 / c).ceil() as u32);
                    let count =
                        resources.anchor_count.get_or_insert_with(|| gpu.frame_state((ch * cw) as usize)).clone();
                    env.insert("anchor:count".into(), Tensor { buf: count, c: 1, h: ch, w: cw, c0: 0, scale: 1.0 });
                }
                if net.anchor_hold {
                    // the hold's cells, a row padded to whole words of bits and the rows to whole workgroups
                    let m = crate::options::hold_cell(hp, wp / swp);
                    let (hwp, hhp) = (swp.div_ceil(m).next_multiple_of(32), shp.div_ceil(m).next_multiple_of(8));
                    let (count, bits, luma) = resources
                        .anchor_hold
                        .get_or_insert_with(|| {
                            let words = |n: u32| gpu.frame_state(n as usize * 4 / gpu.esize());
                            (gpu.frame_state((hwp * hhp) as usize), words(hwp / 32 * hhp), words(hwp * hhp))
                        })
                        .clone();
                    env.insert("anchor:hold".into(), Tensor { buf: count, c: 1, h: hhp, w: hwp, c0: 0, scale: 1.0 });
                    env.insert(
                        "anchor:bits".into(),
                        Tensor { buf: bits, c: 1, h: hhp, w: hwp / 32, c0: 0, scale: 1.0 },
                    );
                    env.insert("anchor:luma".into(), Tensor { buf: luma, c: 1, h: hhp, w: hwp, c0: 0, scale: 1.0 });
                }
            }
            None => eprintln!("anchor: no four-plane pair motion `flow` in the graph env; left out"),
        }
    }
    // convex upsampling's weights read the hidden state, not t: made once a pair instead of in every mid plan run
    if plan_mid.is_some() {
        let mid = &body[ms..];
        for (i, op) in mid.iter().enumerate() {
            if op["op"] != "convex_upsample" || !op["cond"].is_null() {
                continue;
            }
            let h_name = names(op, "in")[0].clone();
            let redefined = mid[..i].iter().any(|o| names(o, "out").contains(&h_name));
            let Some(h) = env.get(&h_name).cloned().filter(|_| !redefined) else { continue };
            let (h, s) = gpu.mat(&h);
            plan.extend(s);
            let (w, s) = convex_weights(&mut cx, &h, &names(op, "w"));
            plan.extend(s);
            env.insert(convex_key(op), w);
        }
    }
    let (pair_live, pair_used): (HashSet<_>, HashSet<_>) = if gpu.workspace.borrow().is_some() {
        (
            env.values().map(|t| Rc::as_ptr(&t.buf.charge)).collect(),
            plan.iter().flat_map(Step::allocations).map(Rc::as_ptr).collect(),
        )
    } else {
        Default::default()
    };
    #[cfg(test)]
    let (retained, pair_buffers) = if net.keep_maps && std::env::var_os("FH_CADENCE_DIAGNOSTICS").is_some() {
        let retained = env
            .values()
            .map(|t| &t.buf)
            .chain([&a.buf, &b.buf])
            .chain(static_age.iter())
            .map(|b| Rc::as_ptr(&b.charge))
            .collect::<std::collections::HashSet<_>>();
        let pair = plan.iter().flat_map(Step::allocations).map(|a| (Rc::as_ptr(a), a.bytes)).collect::<HashMap<_, _>>();
        (retained, pair)
    } else {
        Default::default()
    };
    let tail: &mut Vec<Step> = match plan_mid {
        Some(pm) => {
            // the pair stage's exports stay put for the mid plan
            for v in env.values() {
                cx.pin(v);
            }
            pm
        }
        None => plan,
    };
    let no_refine = !net.refine;
    let kept: Vec<Value>;
    let mid_ops: &[Value] = if no_refine {
        kept = body[ms..].iter().filter(|o| o["cond"] != "use_refine").cloned().collect();
        &kept
    } else {
        &body[ms..]
    };
    build(mid_ops, &mut env, tail, &mut cx);
    // zeros for R_t where nothing made it: refine off, or no residual head (FlyHighFG2)
    if no_refine || !env.contains_key("R_t") {
        let f = env["flow_tq"].clone();
        let n = (3 * f.h * f.w) as usize;
        env.insert("R_t".into(), Tensor { buf: gpu.zeroed(n), c: 3, h: f.h, w: f.w, c0: 0, scale: 1.0 });
    }
    if let (Some(op), true) = (rop, net.fast_render) {
        let ins = names(op, "in");
        let (rt, s) = gpu.mat(&env[ins.get(4).map_or("R_t", String::as_str)]);
        tail.extend(s);
        for (k, t) in [("fast:ftq", env[&ins[2]].clone()), ("fast:vtq", env[&ins[3]].clone()), ("fast:rt", rt)] {
            cx.pin(&t);
            env.insert(k.into(), t);
        }
        let (ftq, vtq, rt) = (&env["fast:ftq"], &env["fast:vtq"], &env["fast:rt"]);
        let (hq, wq) = (ftq.h, ftq.w);
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fh_maps"),
            size: wgpu::Extent3d { width: wq, height: hq, depth_or_array_layers: 3 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let pick = (net.render_flags() & 64 != 0).then(|| {
            let (p, s) = gpu.coherent_pick(vtq, wp);
            tail.extend(s);
            p
        });
        let p = [hq, wq, ftq.c0, vtq.c0, vtq.c, 0, 0, 0];
        let pb = Rc::new(gpu.small(bytemuck::cast_slice(&p)).expect("parameters fit a slab"));
        let pipe = if pick.is_some() { "pack_maps_pick" } else { "pack_maps" };
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: ftq.buf.binding() },
            wgpu::BindGroupEntry { binding: 1, resource: vtq.buf.binding() },
            wgpu::BindGroupEntry { binding: 2, resource: rt.buf.binding() },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&view) },
            wgpu::BindGroupEntry { binding: 4, resource: pb.binding() },
        ];
        let mut bindings = vec![
            crate::Binding::Buffer(ftq.buf.size()),
            crate::Binding::Buffer(vtq.buf.size()),
            crate::Binding::Buffer(rt.buf.size()),
            crate::Binding::Texture(wq, hq),
            crate::Binding::Params,
        ];
        let mut bufs: Vec<&crate::gpu::memory::Buffer> = vec![&*ftq.buf, &*vtq.buf, &*rt.buf];
        if let Some(pk) = pick.as_deref() {
            entries.push(wgpu::BindGroupEntry { binding: 5, resource: pk.binding() });
            bindings.push(crate::Binding::Buffer(pk.size()));
            bufs.push(pk);
        }
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fh_pack_maps"),
            layout: &gpu.pipeline(pipe).get_bind_group_layout(0),
            entries: &entries,
        });
        let m = crate::ops::step::meta(bindings, bytemuck::cast_slice(&p), bufs, Some(pb));
        tail.push(Step::Compute { pipe, bg, groups: ((hq * wq).div_ceil(64), 1, 1), meta: m });
        resources.maps = Some((tex, view));
        if let Some(age) = &static_age {
            env.insert(
                "fast:age".into(),
                Tensor { buf: age.clone(), c: 1, h: shp, w: swp, c0: 0, scale: static_frames as f32 },
            );
            let (th, tw) = (shp / 8, swp / 8);
            let tiles = Tensor { buf: gpu.frame_state((th * tw) as usize), c: 1, h: th, w: tw, c0: 0, scale: 1.0 };
            env.insert("fast:tiles".into(), tiles);
            // static_mask_bits.wgsl: a u32 per 32 pixels of a row (rows of the padded frame; the kernels use the
            // frame's), the mask and the age pass's bits it is made from
            let mw = swp.div_ceil(32);
            for name in ["fast:smask", "fast:old"] {
                let buf = gpu.frame_state((mw * shp) as usize * 4 / gpu.esize());
                env.insert(name.into(), Tensor { buf, c: 1, h: shp, w: mw, c0: 0, scale: 1.0 });
            }
        }
        if net.pin {
            // pin_stats.wgsl: a u32 per pixel, rows of the frame's width
            let buf = gpu.frame_state((wp * hp) as usize * 4 / gpu.esize());
            env.insert("fast:pin".into(), Tensor { buf, c: 1, h: hp, w: wp, c0: 0, scale: 1.0 });
        }
        if net.decisive {
            // photo_stats.wgsl: eight f32
            let buf = gpu.frame_state(32 / gpu.esize());
            env.insert("fast:photo".into(), Tensor { buf, c: 8, h: 1, w: 1, c0: 0, scale: 1.0 });
        }
        env.insert("render".into(), a.clone()); // no full-resolution render tensor on this path
        gpu.remember_tune(&cx.tune);
        *gpu.arena.borrow_mut() = arena_was;
        gpu.arena_ids.borrow_mut().clear();
        let r = env["render"].clone();
        resources.workspace = gpu.workspace.replace(workspace_was);
        resources.weights = cx.weights;
        resources.contrail_gate = cx.contrail_gate.take();
        return (r, env, cx.t_deps);
    }
    if let Some(op) = rop {
        let ins = names(op, "in"); // A, B, flow_tq, vis_tq, R_t; FlyHighFG2's lacks R_t and reads the zeros
        let (mut ftq, mut vtq) = (env[&ins[2]].clone(), env[&ins[3]].clone());
        let (mut rt, s) = gpu.mat(&env[ins.get(4).map_or("R_t", String::as_str)]);
        tail.extend(s);
        if cx.middle {
            // the frames read the middle's maps after the pair stage may have run again (timing), and the arena can
            // have handed their buffers on from a tensor of it: buffers of their own, as the fast render's texture
            let e = gpu.esize() as u64;
            for x in [&mut ftq, &mut vtq, &mut rt] {
                let n = x.c * x.h * x.w;
                let held = gpu.frame_state(n as usize);
                let so = (x.c0 * x.h * x.w) as u64 * e;
                tail.push(Step::Copy { src: x.buf.clone(), so, dst: held.clone(), dof: 0, size: n as u64 * e });
                *x = Tensor { buf: held, c0: 0, ..x.clone() };
            }
        }
        let (fsx, fsy) = (ftq.scale * wp as f32 / iwp as f32, ftq.scale * hp as f32 / ihp as f32);
        let (o, s) = gpu.render_ex_to(
            &RenderInputs { a, b, flow: &ftq, vis: &vtq, residual: &rt },
            &RenderOpts {
                fsx,
                fsy,
                cubic: net.cubic,
                flags: cx.render_flags,
                static_age: static_age.as_deref().map(|b| (b, static_frames)),
                age_tiles: cx.age_tiles.as_deref(),
                t: cx.t,
            },
            cx.render_target.as_ref(),
        );
        render_t_dep(&mut cx.t_deps, cx.render_flags, &s);
        tail.extend(s);
        cx.pin(&o);
        env.insert(names(op, "out")[0].clone(), o);
    }
    if let Some(age) = &static_age {
        if net.repair == 2 {
            env.insert(
                "static:age".into(),
                Tensor { buf: age.clone(), c: 1, h: hp, w: wp, c0: 0, scale: static_frames as f32 },
            );
        }
        // the whole padded plane: the padding replicates the frame's edge, so the neighbourhood test stays valid there
        let r = &env["render"];
        assert!(r.c0 == 0 && (r.h, r.w) == (hp, wp), "keep_static: render is not a full-resolution plain tensor");
        tail.push(gpu.compute_step(
            "keep_static",
            &[age, &a.buf, &b.buf],
            bytemuck::bytes_of(&static_p),
            &r.buf,
            workgroups_2d(wp, hp, 1),
        ));
    }
    resources.middle = tail
        .iter()
        .position(|s| matches!(s, Step::Compute { pipe: "render" | "render_static", .. }))
        .filter(|_| cx.middle);
    resources.workspace = gpu.workspace.replace(workspace_was);
    if let Some(workspace) = resources.workspace.as_mut() {
        // only data that crosses the pair/mid boundary or feeds the GMHS stats/composite must stay pair-local
        let mid: HashSet<_> = tail.iter().flat_map(Step::allocations).map(Rc::as_ptr).collect();
        let mut retained: HashSet<_> = pair_live.intersection(&mid).copied().collect();
        retained.extend(env.get("gm_maps").map(|m| Rc::as_ptr(&m.buf.charge)));
        let used = mid.into_iter().chain(pair_used).collect();
        resources.layout_mismatch = !workspace.finish(&retained, &used);
    }
    #[cfg(test)]
    if !retained.is_empty() {
        let weights = cx
            .weights
            .raw
            .values()
            .chain(cx.weights.gemm.values().map(|b| &b.0))
            .chain(cx.weights.tap.values().map(|b| &b.0))
            .map(|b| Rc::as_ptr(&b.charge))
            .collect::<std::collections::HashSet<_>>();
        let mut bytes = pair_buffers;
        bytes.extend(tail.iter().flat_map(Step::allocations).map(|a| (Rc::as_ptr(a), a.bytes)));
        bytes.remove(&Rc::as_ptr(&gpu.zero.charge));
        bytes.remove(&Rc::as_ptr(&gpu.ones.charge));
        let (mut w, mut r, mut tmp) = (0, 0, 0);
        for (id, size) in bytes {
            if weights.contains(&id) {
                w += size;
            } else if retained.contains(&id) {
                r += size;
            } else {
                tmp += size;
            }
        }
        eprintln!("plan {wp}x{hp}: weights={w}, retained={r}, workspace={tmp}");
    }
    gpu.remember_tune(&cx.tune);
    *gpu.arena.borrow_mut() = arena_was; // released scratch that nobody took is dropped here (VRAM freed)
    gpu.arena_ids.borrow_mut().clear();
    let r = env["render"].clone();
    resources.weights = cx.weights;
    resources.contrail_gate = cx.contrail_gate.take();
    (r, env, cx.t_deps)
}
