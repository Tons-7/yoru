//! Texture-path generator (native and browser): the host keeps its frames in GPU textures (a ring the runtime owns and
//! the host writes into), the runtime runs the pair stage on any two slots and synthesises output frames into storage
//! texture views, with no CPU bytes. Same contract as `api::Generator`:
//! - Realtime: `push_slot(s)` runs the pair (previous slot, s); `generate(t, out)` synthesises phase t of that pair.
//! - Video: one frame of lookahead and rotating pair contexts (prev / cur / next; without cadence cur / next).
//!   `push_slot(s)` runs the pair (previous, s) in the "next" context; the interval that can now be generated is
//!   [f_{n-2}, f_{n-1}) = the "cur" context. With `cadence`, each pair's jump / hold statistics (GMHS maps) re-time
//!   elements animated on 2s: the real slot of the interval is then synthesised too (`generate(0.0, out)` returns
//!   true) and the host must present that output instead of its source frame.
//!
//! Statistics come back through a tagged async readback. Hosts resolve it before the interval's first `generate`.
use crate::gmhs::{CadenceScratch, PairStats, StatsRun};
use crate::gpu::memory::Charge;
use crate::gpu::slices::{slice_ends, split_step, step_weights, SliceTiming, Slices, StepCosts, StepKey};
use crate::net::build::PlanResources;
use crate::pan::PanRepair;
use crate::{clone_step, gmhs, Blob, Gpu, NetOpts, SessionExt, Step, TimedRun};
use anyhow::{Context, Result};
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// Still shot: some pair of the window changed less than this share of cells; a camera move changes most.
const STILL_MAX: f32 = 0.01;
/// Still-shot cadence: a new drawing changes at least this share of cells (and a quarter of a typical step).
const STEP_MIN: f32 = 0.0005;
const HIST: usize = 16;

/// How an output frame of the current interval is re-timed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Retime {
    /// pair context (session index) that renders the element
    pub sess: usize,
    /// phase inside that pair
    pub te: f32,
    /// still shot: render the whole frame from the element pair (no mask)
    pub full: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexMode {
    Realtime,
    Video,
}

/// Frame size, fine iterations, network size, mode, repair level (0..2; cadence needs >= 1 and raises 0 to 1),
/// cadence re-timing (video mode only), render sampler (None = the model's), static protection
/// (`NetOpts::keep_static`), fast render (`NetOpts::fast_render`, not with cadence), linear_t (with fast render: the
/// t-dependent network runs once per pair at t = 0.5, other phases scale its motion linearly).
#[derive(Clone, Debug)]
pub struct TexOptions {
    pub w: u32,
    pub h: u32,
    pub k: u32,
    pub iw: u32,
    pub ih: u32,
    pub mode: TexMode,
    pub repair: u32,
    pub cadence: bool,
    pub cubic: Option<bool>,
    pub keep_static: bool,
    pub static_frames: u32,
    pub static_tolerance: u32,
    pub fast_render: bool,
    pub linear_t: bool,
    pub protection_mask: bool,
    /// nearest-source regions (`NetOpts::near`), in either mode
    pub near: bool,
    /// precise motion (`SessionOptions::precise_motion`): the two-level pair stage; `iw` x `ih` is its fine level
    pub precise: bool,
    /// fine iterations on the lifted level of precise motion (`options::PRECISE_ITERATIONS`)
    pub precise_iterations: u32,
    /// the residual head of the t-dependent network
    pub refine: bool,
    /// Static protection on 2 x 2 cells of the frame (`StaticProtection::cell` 2), a stage `k` auto steps down to.
    pub static_half: bool,
    /// FH_Anchor (`NetOpts::anchor`), with static protection and the fast render
    pub anchor: bool,
    /// its hold (`NetOpts::anchor_hold`), off by default: only a stage search that times it runs it unasked
    pub anchor_hold: bool,
    /// `SessionOptions::blend`, realtime only; FH_V1 needs the fast render, without it the blend is soft
    pub blend: crate::Blend,
    /// `SessionOptions::pin`, realtime with the fast render only
    pub pin: bool,
    /// `SessionOptions::contrail`, realtime only
    pub contrail: crate::Contrail,
    /// `SessionOptions::frames`
    pub frames: crate::Frames,
    /// `SessionOptions::crosswind`, with the fast render and `linear_t`
    pub crosswind: bool,
    /// `SessionOptions::vernier`, with the fast render and `linear_t`
    pub vernier: bool,
}
impl TexOptions {
    /// defaults: k 1, internal size `default_internal`, realtime, repair `DEFAULT_REPAIR`, no cadence, model sampler,
    /// static protection on
    pub fn new(w: u32, h: u32) -> TexOptions {
        let precise =
            crate::options::precise_default() != crate::PreciseMotion::Off && crate::options::precise_applies(w, h);
        let (iw, ih) = if precise { crate::options::precise_internal(w, h) } else { crate::default_internal(w, h) };
        TexOptions {
            w,
            h,
            k: 1,
            iw,
            ih,
            mode: TexMode::Realtime,
            repair: crate::DEFAULT_REPAIR,
            cadence: false,
            cubic: None,
            keep_static: true,
            static_frames: crate::DEFAULT_STATIC_FRAMES,
            static_tolerance: crate::DEFAULT_STATIC_TOLERANCE,
            fast_render: false,
            linear_t: false,
            protection_mask: false,
            near: crate::options::near_default(),
            precise,
            precise_iterations: crate::options::PRECISE_ITERATIONS,
            refine: true,
            static_half: false,
            anchor: crate::options::anchor_default(),
            anchor_hold: crate::options::anchor_hold_override().unwrap_or(false),
            blend: crate::options::blend_default(),
            pin: crate::options::pin_default(),
            contrail: crate::options::contrail_default(),
            frames: crate::Frames::default(),
            crosswind: crate::options::crosswind_default(),
            vernier: crate::options::vernier_default(),
        }
    }
}

/// Usages the generator needs of an output slot: the render's storage writes, the camera warp's reads and copies,
/// the host's copies out.
pub const OUTPUT_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::STORAGE_BINDING
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::COPY_SRC)
    .union(wgpu::TextureUsages::COPY_DST);

/// A slot beside its texture: the memory charge of a texture the engine made (none for the host's), and whether the
/// host removed it. A removed slot keeps its index with a 1 x 1 stand-in, so the slots after it keep theirs.
struct Slot {
    _charge: Option<Charge>,
    removed: bool,
}

fn stand_in(t: wgpu::Texture) -> (wgpu::Texture, wgpu::TextureView) {
    let v = t.create_view(&wgpu::TextureViewDescriptor::default());
    (t, v)
}

/// Puts `tex` into the first removed slot, else a new one; the slot.
fn place(
    slots: &mut Vec<(wgpu::Texture, wgpu::TextureView)>,
    state: &mut Vec<Slot>,
    tex: wgpu::Texture,
    charge: Option<Charge>,
) -> usize {
    let entry = stand_in(tex);
    let slot = Slot { _charge: charge, removed: false };
    match state.iter().position(|s| s.removed) {
        Some(i) => {
            slots[i] = entry;
            state[i] = slot;
            i
        }
        None => {
            slots.push(entry);
            state.push(slot);
            slots.len() - 1
        }
    }
}

pub struct GenTex {
    pub opts: TexOptions,
    pub sess: Vec<SessionExt>,
    pub ins: Vec<(wgpu::Texture, wgpu::TextureView)>,
    pub outs: Vec<(wgpu::Texture, wgpu::TextureView)>,
    in_slots: Vec<Slot>,
    out_slots: Vec<Slot>,
    order: [usize; 3],
    stats: [PairStats; 3],
    scratch: Option<CadenceScratch>,
    pan: Option<RefCell<PanRepair>>,
    slots: Vec<usize>,
    n_pushed: u64,
    pending: Option<PendingPairStats>,
    generation: Rc<()>,
    hist: VecDeque<PairStats>, // oldest first; back = the lookahead pair
    half_done: bool,           // linear_t or renders_middle: the t = 0.5 maps of the current pair are computed
    encoded: Option<usize>,    // realtime: the slot whose frame the session last took as frame B
    idle: bool,
    /// The pair stage of the last push while its slices go out (`slice`); anything else that runs flushes it first.
    slices: RefCell<Option<Slices>>,
    /// What each step of the pair stage costs, by kernel and grid, for cutting it into slices; measured on the first
    /// sliced pair.
    step_costs: RefCell<HashMap<StepKey, f64>>,
    measuring: RefCell<Option<StepCosts>>,
    /// The parts of the steps a sliced pair runs in parts (`split_step`), by the step's meta and the slices.
    parts: RefCell<HashMap<(usize, u32), Vec<Step>>>,
    /// The GPU memory the build left reserved: the plans' buffers, textures and bind groups.
    plan_bytes: u64,
    /// HDR frames: the input slots' analysis views and pictures (`crate::hdr`)
    hdr: Option<Rc<crate::hdr::HdrIn>>,
}

struct PairKey {
    generation: Rc<()>,
    sequence: u64,
}

/// In-flight readback for one cadence pair. Finish it before passing it back to the stream.
pub struct PendingPairStats {
    key: PairKey,
    run: StatsRun,
}

/// Completed statistics bound to their original stream generation and pair.
pub struct FinishedPairStats {
    key: PairKey,
    stats: PairStats,
}

impl PendingPairStats {
    pub async fn finish(self) -> Result<FinishedPairStats> {
        Ok(FinishedPairStats { key: self.key, stats: self.run.finish().await? })
    }
}

/// What the host can do after a push.
#[derive(Clone, Copy, Debug, Default)]
pub struct PushInfo {
    /// an interval can be generated now
    pub ready: bool,
    /// input slot of the source frame that starts the generatable interval (Realtime: the newest slot; Video: f_{n-2})
    pub base_slot: usize,
    /// Video + cadence: the base real frame will be re-synthesised by `generate(0.0, ..)`; present that instead
    pub real_replaced: bool,
}

/// The cadence decision for phase `t` of the current interval [k, k+1] from the per-pair statistics `hist` (oldest
/// first; the last entry is the lookahead pair (k+1, k+2), the one before it the current pair) and the session order
/// `order` (prev, cur, next pair contexts): which pair renders the element, at what phase. Pure: the host-independent
/// part of `GenTex::retime`, so it is tested on synthetic histories.
///
/// Animation drawn on 2s / 3s / 4s holds every drawing for several video frames. The drawings are placed on a
/// uniform path: drawing j (first shown at frame f_j, held until f_{j+1}) is reached at the middle of its hold,
/// c_j = f_j + (f_{j+1} - f_j - 1) / 2, and between c_j and c_{j+1} the element is rendered from the pair whose
/// second frame is f_{j+1} (the transition into the next drawing) at phase (tau - c_j) / (c_{j+1} - c_j).
/// Only the prev / cur / next pairs exist, which covers holds of up to 3 frames exactly (one frame of lookahead);
/// unknown future holds use the recent hold length. Drawing changes ("steps") come from the plain frame change on a
/// still shot (any new drawing, however slow, while a held one is an exact copy) and from the element-vs-global
/// motion rule during camera moves. A step between two steps (hold 1) is continuous motion and is left alone;
/// nothing is re-timed across a scene cut.
pub fn cadence_retime(hist: &VecDeque<PairStats>, order: &[usize; 3], t: f32) -> Option<Retime> {
    let n = hist.len();
    if n < 2 {
        return None;
    }
    let cur = n - 2;
    let lo = hist.iter().rposition(|s| s.cut).map_or(0, |i| i + 1);
    if lo > cur {
        return None;
    }
    let still = hist.iter().skip(lo).any(|s| s.changed < STILL_MAX);
    // at least a quarter of a typical (top-third) step: grain animated on 1s stays below it
    let mut ch: Vec<f32> = hist.iter().skip(lo).map(|s| s.changed).collect();
    ch.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let top = &ch[..(ch.len() / 3).max(1)];
    let step_thr = STEP_MIN.max(0.25 * top[top.len() / 2]);
    let step = |s: &PairStats| !s.cut && if still { s.changed > step_thr } else { s.jump };
    // drawing starts as offsets from k: pair i spans (i - cur, i - cur + 1); a step starts one at its second frame
    let rel = |i: usize| i as i32 - cur as i32;
    let known: Vec<i32> = (lo..n).filter(|&i| step(&hist[i])).map(|i| rel(i) + 1).collect();
    if known.is_empty() {
        return None;
    }
    let mut d: Vec<i32> = known.windows(2).map(|w| w[1] - w[0]).collect();
    d.sort_unstable();
    let l_est = if d.is_empty() { 2 } else { d[d.len() / 2].clamp(1, 4) };
    // virtual neighbours: a hold before the first known start, and the next start beyond the lookahead (k + 2)
    let mut starts = Vec::with_capacity(known.len() + 3);
    starts.push((known[0] - l_est).min(rel(lo)));
    starts.extend_from_slice(&known);
    let last = *known.last().unwrap();
    let s1 = (last + l_est).max(3);
    starts.push(s1);
    starts.push(s1 + l_est);
    let centre = |m: usize| starts[m] as f32 + (starts[m + 1] - starts[m] - 1) as f32 / 2.0;
    let tau = t;
    let m = (0..starts.len() - 2).find(|&m| centre(m) <= tau && tau < centre(m + 1))?;
    let (l0, l1) = (starts[m + 1] - starts[m], starts[m + 2] - starts[m + 1]);
    if l0 == 1 && l1 == 1 {
        return None;
    }
    let q = starts[m + 1] - 1; // transition pair, as an offset from the current pair
    let qi = cur as i32 + q;
    if !(-1..=1).contains(&q) || qi < lo as i32 || qi >= n as i32 || !step(&hist[qi as usize]) {
        return None;
    }
    let sess = order[(q + 1) as usize];
    let te = ((tau - centre(m)) / (centre(m + 1) - centre(m))).clamp(0.0, 1.0);
    Some(Retime { sess, te, full: still })
}

impl GenTex {
    pub fn new(
        gpu: &Gpu,
        blob: &Blob,
        ops: &[Value],
        opts: TexOptions,
        tune: Option<&crate::TuneTable>,
    ) -> Result<GenTex> {
        let before = gpu.memory.report().live_bytes;
        let mut gen = gpu.build_plans(|| gpu.checked(|| GenTex::build(gpu, blob, ops, opts, tune)))?;
        gen.plan_bytes = gpu.memory.report().live_bytes.saturating_sub(before);
        Ok(gen)
    }

    /// The GPU memory the generator reserves: its plans, the slots it made (not the host's textures), of HDR frames
    /// every input slot's view and converted frame, and what FH_Crosswind and FH_Vernier keep of every
    /// input slot from its first pair on.
    pub fn bytes(&self) -> u64 {
        let slots = self.in_slots.iter().chain(&self.out_slots).filter_map(|s| s._charge.as_ref()).map(|c| c.bytes);
        // an HDR input slot's view and converted frame, made with its first frame, for the host's slots too
        let inputs = self.in_slots.iter().filter(|s| !s.removed).count() as u64;
        let hdr = self.hdr.as_ref().map_or(0, |h| h.slot_bytes() * inputs);
        let planes = self.sess.iter().map(|s| s.motion_fix_plane_bytes()).sum::<u64>() * inputs;
        self.plan_bytes + slots.sum::<u64>() + hdr + planes
    }

    fn build(
        gpu: &Gpu,
        blob: &Blob,
        ops: &[Value],
        opts: TexOptions,
        tune: Option<&crate::TuneTable>,
    ) -> Result<GenTex> {
        let mut opts = opts;
        opts.precise &= crate::options::precise_applies(opts.w, opts.h);
        // a Session or a Stream opened from session options leaves it out before the internal size is picked
        anyhow::ensure!(
            !opts.precise || blob.lifts(),
            "precise motion is not for this model: its meta gives no lifted level (lifted_iterations 0)"
        );
        if let Some(n) = blob.lifted_iterations {
            opts.precise_iterations = opts.precise_iterations.min(n.max(1));
        }
        anyhow::ensure!((1..=3).contains(&opts.k), "k must be 1..3");
        if let Some((lo, hi)) = blob.k_range {
            anyhow::ensure!((lo..=hi).contains(&opts.k), "k {} is outside the model's K_range {lo}..={hi}", opts.k);
        }
        anyhow::ensure!(opts.repair <= 2, "repair must be 0..2");
        anyhow::ensure!(opts.w >= 64 && opts.h >= 64, "frame size too small (min 64 x 64)");
        anyhow::ensure!(
            opts.iw >= 32 && opts.ih >= 32 && opts.iw <= opts.w && opts.ih <= opts.h,
            "internal size must be within 32 x 32 .. the frame size"
        );
        let cadence = opts.mode == TexMode::Video && opts.cadence;
        // video draws from the pair before the newest; only cadence reads the pair before that
        let n_sess = match opts.mode {
            TexMode::Video if cadence => 3,
            TexMode::Video => 2,
            TexMode::Realtime => 1,
        };
        let net = NetOpts {
            repair: if cadence { opts.repair.max(1) } else { opts.repair },
            keep_maps: cadence,
            cubic: opts.cubic.unwrap_or(blob.render_cubic),
            keep_static: opts.keep_static,
            static_frames: opts.static_frames,
            static_tolerance: opts.static_tolerance,
            // cadence composites from the full-resolution render maps the fast render does not make
            fast_render: opts.fast_render && !cadence,
            protection_mask: opts.protection_mask,
            // TODO: realtime only; video keeps the soft blend until it is validated there
            // FH_V1 on the fast render only: the exact static render with the pick binds nine storage buffers (limit 8)
            decisive: opts.mode == TexMode::Realtime
                && (opts.blend == crate::Blend::Decisive || (opts.blend == crate::Blend::FhV1 && opts.fast_render)),
            coherent: opts.blend == crate::Blend::FhV1,
            contrail: opts.contrail != crate::Contrail::Off && opts.mode == TexMode::Realtime,
            contrail_gate: opts.contrail == crate::Contrail::Mouse,
            // only behind static protection's three-pair gate (render_static_src); render_tex has none
            still: crate::options::still_default()
                && opts.keep_static
                && opts.mode == TexMode::Realtime
                && !opts.fast_render,
            pin: opts.pin && opts.mode == TexMode::Realtime && opts.fast_render,
            near: opts.near,
            cascade: crate::options::cascade_for(opts.precise, opts.precise_iterations).0,
            cascade_iters: crate::options::cascade_for(opts.precise, opts.precise_iterations).1,
            refine: opts.refine,
            static_half: opts.static_half,
            anchor: opts.anchor,
            anchor_hold: opts.anchor_hold,
            vis4: blob.vis4,
            frames: opts.frames,
            // the stage corrects the maps of the middle, which only `linear_t` draws every frame from
            motion_fix: if opts.fast_render && opts.linear_t && !cadence {
                u32::from(opts.crosswind) | u32::from(opts.vernier) << 1
            } else {
                0
            },
        };
        gpu.check_frame((opts.w, opts.h), (opts.iw, opts.ih), &net)?;
        let mut sess = Vec::new();
        let mut resources = PlanResources::default();
        // Every mid consumes the render before the next one, including the compositor's saved background.
        if cadence {
            resources.render = Some(gpu.alloc((3 * (opts.w.div_ceil(32) * 32) * (opts.h.div_ceil(32) * 32)) as usize));
        }
        let can_share_workspace = n_sess > 1 && std::env::var_os("FH_NO_ARENA").is_none();
        let mut warmed_tune = None;
        for attempt in 0..3 {
            resources.workspace = (can_share_workspace && attempt < 2).then(Default::default);
            resources.layout_mismatch = false;
            for _ in 0..n_sess {
                sess.push(SessionExt::new_with(
                    gpu,
                    blob,
                    ops,
                    opts.w,
                    opts.h,
                    opts.k,
                    opts.iw,
                    opts.ih,
                    warmed_tune.as_ref().or(tune),
                    &net,
                    &mut resources,
                ));
                if resources.layout_mismatch {
                    break;
                }
            }
            if !resources.layout_mismatch {
                break;
            }
            // HACK: cold native autotune can change the allocation trace; retry with its choices, else private arenas
            sess.clear();
            if attempt == 0 {
                let mut choices = gpu.tune.borrow().clone();
                choices.extend(tune.into_iter().flatten().map(|(k, v)| (*k, *v)));
                warmed_tune = Some(choices);
            }
        }
        for s in &sess {
            gpu.check_groups(&s.plan_pair)?;
            gpu.check_groups(&s.plan_mid)?;
        }
        let hdr = net.frames.hdr().then(|| Rc::new(crate::hdr::HdrIn::new(gpu, net.frames, opts.w, opts.h)));
        for s in &mut sess {
            s.hdr = hdr.clone();
        }
        let pan = (opts.repair == 2 && !opts.protection_mask)
            .then(|| RefCell::new(PanRepair::new(gpu, opts.w, opts.h, &sess)));
        let scratch = if cadence {
            Some(CadenceScratch::new(gpu, &sess[0]).context("cadence: GMHS maps missing")?)
        } else {
            None
        };
        Ok(GenTex {
            opts,
            sess,
            ins: Vec::new(),
            outs: Vec::new(),
            in_slots: Vec::new(),
            out_slots: Vec::new(),
            // with two sessions order[0] is unused and the newest pair alternates between them
            order: if n_sess == 2 { [0, 0, 1] } else { [0, 1, 2] },
            stats: [PairStats::default(); 3],
            scratch,
            pan,
            slots: Vec::new(),
            n_pushed: 0,
            pending: None,
            generation: Rc::new(()),
            hist: VecDeque::new(),
            half_done: false,
            encoded: None,
            idle: false,
            slices: RefCell::new(None),
            step_costs: RefCell::new(HashMap::new()),
            measuring: RefCell::new(None),
            parts: RefCell::new(HashMap::new()),
            plan_bytes: 0,
            hdr,
        })
    }
    pub fn add_input(&mut self, gpu: &Gpu) -> usize {
        let format = self.opts.frames.texture_format();
        let t = gpu.input_texture_f(self.opts.w, self.opts.h, format, &format!("fh_vin_{}", self.ins.len()));
        let charge = gpu.memory.rgba8_slot(&t);
        place(&mut self.ins, &mut self.in_slots, t, Some(charge))
    }
    /// A texture the host owns (imported from another API, or its own) as an input slot: the frame size, rgba8 or
    /// bgra8, sampleable.
    pub fn add_input_texture(&mut self, tex: wgpu::Texture) -> Result<usize> {
        anyhow::ensure!(
            tex.width() == self.opts.w && tex.height() == self.opts.h,
            "input texture is {}x{}, the generator takes {}x{}",
            tex.width(),
            tex.height(),
            self.opts.w,
            self.opts.h
        );
        crate::hdr::check_input(&self.opts.frames, tex.format())?;
        anyhow::ensure!(tex.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING), "input texture is not sampleable");
        Ok(place(&mut self.ins, &mut self.in_slots, tex, None))
    }
    pub fn add_output(&mut self, gpu: &Gpu) -> usize {
        let format = self.opts.frames.texture_format();
        let t = gpu.output_texture_f(self.opts.w, self.opts.h, format, &format!("fh_vout_{}", self.outs.len()));
        let charge = gpu.memory.rgba8_slot(&t);
        place(&mut self.outs, &mut self.out_slots, t, Some(charge))
    }
    /// A texture the host owns (imported from another API, or its own) as an output slot: the frame size, rgba8unorm
    /// (the render writes it as a storage texture), with the usages of the engine's own outputs.
    pub fn add_output_texture(&mut self, tex: wgpu::Texture) -> Result<usize> {
        anyhow::ensure!(
            tex.width() == self.opts.w && tex.height() == self.opts.h,
            "output texture is {}x{}, the generator writes {}x{}",
            tex.width(),
            tex.height(),
            self.opts.w,
            self.opts.h
        );
        crate::hdr::check_output(&self.opts.frames, tex.format())?;
        let need = OUTPUT_USAGE;
        anyhow::ensure!(tex.usage().contains(need), "output texture usage {:?}: {need:?} needed", tex.usage());
        Ok(place(&mut self.outs, &mut self.out_slots, tex, None))
    }
    pub fn has_input(&self, slot: usize) -> bool {
        self.in_slots.get(slot).is_some_and(|s| !s.removed)
    }
    pub fn has_output(&self, out: usize) -> bool {
        self.out_slots.get(out).is_some_and(|s| !s.removed)
    }
    /// Releases input slot `slot`: the engine's own texture, or its hold on the host's. The next input added takes
    /// the index. Not a slot of the pairs the generator still reads.
    pub fn remove_input(&mut self, gpu: &Gpu, slot: usize) -> Result<()> {
        anyhow::ensure!(self.has_input(slot), "no input slot {slot}");
        anyhow::ensure!(!self.slots.contains(&slot), "input slot {slot} holds a frame the generator still reads");
        self.ins[slot] = stand_in(gpu.input_texture_l(1, 1, "fh_removed"));
        self.in_slots[slot] = Slot { _charge: None, removed: true };
        if let Some(h) = &self.hdr {
            h.forget(slot);
        }
        self.forget_slots();
        Ok(())
    }
    fn forget_slots(&self) {
        self.sess.iter().for_each(SessionExt::forget_slots);
        if let Some(pan) = &self.pan {
            pan.borrow_mut().forget_slots();
        }
        if let Some(sc) = &self.scratch {
            sc.forget_slots();
        }
    }
    /// `remove_input` for an output slot.
    pub fn remove_output(&mut self, gpu: &Gpu, out: usize) -> Result<()> {
        anyhow::ensure!(self.has_output(out), "no output slot {out}");
        self.outs[out] = stand_in(gpu.output_texture_l(1, 1, "fh_removed"));
        self.out_slots[out] = Slot { _charge: None, removed: true };
        self.forget_slots();
        Ok(())
    }
    /// Writes the protection mask (`TexOptions::protection_mask`) into every session of the generator.
    pub fn write_mask(&self, gpu: &Gpu, mask: &[u8]) -> Result<()> {
        self.flush_slices();
        self.sess.iter().try_for_each(|s| s.write_mask(gpu, mask))
    }
    pub fn warmup(&self) -> usize {
        if self.opts.mode == TexMode::Video {
            3
        } else {
            2
        }
    }
    /// Forget the pushed frames (seek, decoder gap): the next pushes warm up again; the pair contexts stay built.
    pub fn reset_history(&mut self) {
        self.flush_slices();
        self.slots.clear();
        self.n_pushed = 0;
        self.stats = [PairStats::default(); 3];
        self.pending = None;
        self.generation = Rc::new(());
        self.hist.clear();
        self.encoded = None;
        self.idle = false;
    }
    pub fn stats(&self) -> [PairStats; 3] {
        self.stats
    }
    pub fn cadence(&self) -> bool {
        self.scratch.is_some()
    }

    fn pair_steps(&self, gpu: &Gpu, pair: usize, a: usize, b: usize) -> Vec<Step> {
        self.pair_steps_from(gpu, pair, a, b, false)
    }
    fn pair_steps_from(&self, gpu: &Gpu, pair: usize, a: usize, b: usize, carried: bool) -> Vec<Step> {
        let (a, b) = ((a, &self.ins[a].1), (b, &self.ins[b].1));
        let mut steps = self.sess[pair].pair_steps_from(gpu, a, b, carried);
        if let Some(pan) = &self.pan {
            pan.borrow_mut().search(gpu, pair, a, b, &mut steps);
        }
        steps
    }
    /// The last pair's stage again, for its GPU time (`SessionExt::pair_rerun_steps`).
    fn last_pair_rerun(&self, gpu: &Gpu) -> Option<Vec<Step>> {
        self.flush_slices();
        let n = self.slots.len();
        if n < 2 {
            return None;
        }
        let (a, b) = (self.slots[n - 2], self.slots[n - 1]);
        let (a, b) = ((a, &self.ins[a].1), (b, &self.ins[b].1));
        let mut steps = self.sess[0].pair_rerun_steps(gpu, a, b);
        if let Some(pan) = &self.pan {
            pan.borrow_mut().search(gpu, 0, a, b, &mut steps);
        }
        Some(steps)
    }

    fn repair_pan(&self, gpu: &Gpu, steps: &mut Vec<Step>, pair: usize, slots: (usize, usize), out: usize, t: f32) {
        if let Some(pan) = &self.pan {
            let (a, b) = slots;
            steps.push(pan.borrow_mut().render(
                gpu,
                pair,
                (a, &self.ins[a].1),
                (b, &self.ins[b].1),
                (out, &self.outs[out].1),
                t,
            ));
        }
    }

    /// The host wrote the newest source frame into input slot `slot`: run its pair. Video + cadence: the pair's
    /// statistics readback is started; call `take_stats()` (native) or await it (browser) before generating.
    pub fn push_slot(&mut self, gpu: &Gpu, slot: usize) -> Result<PushInfo> {
        self.push_slot_ex(gpu, slot, 1, false).map(|(info, _)| info)
    }

    /// `push_slot` with the pair submitted under timestamp queries: the run to await for its GPU milliseconds (None
    /// without timestamps, or when no pair ran).
    pub fn push_slot_timed(&mut self, gpu: &Gpu, slot: usize) -> Result<(PushInfo, Option<TimedRun>)> {
        self.push_slot_ex(gpu, slot, 1, true)
    }

    /// `push_slot` (realtime; video mode pushes whole) with the pair stage cut into `slices` of about equal GPU time:
    /// the first is submitted now, `slice` submits each next one, and whatever else runs on the generator first
    /// submits those left, so every frame comes out as from a whole pair. `timed`: the run to await for the GPU time
    /// of all the slices (the device's deferred timestamp resolve, Metal, times a whole pair instead), None on the
    /// sliced pair that measures what each step costs.
    pub fn push_slot_sliced(
        &mut self,
        gpu: &Gpu,
        slot: usize,
        slices: u32,
        timed: bool,
    ) -> Result<(PushInfo, Option<TimedRun>)> {
        self.push_slot_ex(gpu, slot, slices, timed)
    }

    /// Submits the next slice of the pair `push_slot_sliced` started; the slices left after it (0: the pair is all
    /// submitted).
    pub fn slice(&self) -> u32 {
        let mut pending = self.slices.borrow_mut();
        let Some(s) = pending.as_mut() else { return 0 };
        if s.next() {
            *pending = None;
            return 0;
        }
        s.left() as u32
    }

    /// Slices of the last pair not submitted yet.
    pub fn slices_left(&self) -> u32 {
        self.slices.borrow().as_ref().map_or(0, |s| s.left() as u32)
    }

    /// Submits the slices left of the last pair at once.
    pub fn flush_slices(&self) {
        if let Some(s) = self.slices.borrow_mut().take() {
            s.flush();
        }
    }

    fn submit_sliced(&self, gpu: &Gpu, steps: &[Step], slices: u32, timed: bool) -> Option<TimedRun> {
        if timed && gpu.defer_timing_resolve() {
            return run(gpu, steps, true);
        }
        self.take_step_costs(gpu);
        let steps = self.with_parts(gpu, steps, slices);
        let measure = self.step_costs.borrow().is_empty() && self.measuring.borrow().is_none();
        let timing = match (measure, timed) {
            (true, _) => SliceTiming::Steps,
            (false, true) => SliceTiming::Total,
            (false, false) => SliceTiming::None,
        };
        let ends = slice_ends(&step_weights(&steps, &self.step_costs.borrow()), slices as usize);
        let (mut sliced, run, costs) = gpu.record_slices(&steps, &ends, timing);
        if costs.is_some() {
            *self.measuring.borrow_mut() = costs;
        }
        if !sliced.next() {
            *self.slices.borrow_mut() = Some(sliced);
        }
        run
    }

    /// `steps` with each step that can run in parts (`split_step`) cut into up to `slices`, the parts kept for the next
    /// pairs (a browser collects every bind group made per frame).
    fn with_parts(&self, gpu: &Gpu, steps: &[Step], slices: u32) -> Vec<Step> {
        let mut cache = self.parts.borrow_mut();
        let mut out = Vec::with_capacity(steps.len() + slices as usize);
        for s in steps {
            if let Step::Compute { meta, .. } = s {
                let key = (Rc::as_ptr(meta) as usize, slices);
                if let std::collections::hash_map::Entry::Vacant(v) = cache.entry(key) {
                    if let Some(parts) = split_step(gpu, s, slices) {
                        v.insert(parts);
                    }
                }
                if let Some(parts) = cache.get(&key) {
                    out.extend(parts.iter().map(clone_step));
                    continue;
                }
            }
            out.push(clone_step(s));
        }
        out
    }

    /// Takes the step costs of the measuring pair once they are back (a failed measurement is taken again).
    fn take_step_costs(&self, gpu: &Gpu) {
        let Some(rb) = self.measuring.borrow_mut().take() else { return };
        #[cfg(not(target_arch = "wasm32"))]
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        #[cfg(target_arch = "wasm32")]
        let _ = gpu;
        match rb.try_finish() {
            Err(rb) => *self.measuring.borrow_mut() = Some(rb),
            Ok(Ok(costs)) => {
                // a browser rounds timestamps (Chrome to 0.1 ms): a short step reads 0, and weighs less than any other
                let valid = |ms: &f64| (0.0..1e3).contains(ms);
                let least = costs.iter().map(|c| c.1).filter(|ms| valid(ms) && *ms > 0.0).fold(f64::INFINITY, f64::min);
                let mut sum: HashMap<StepKey, (f64, u32)> = HashMap::new();
                for (k, ms) in costs.into_iter().filter(|(_, ms)| valid(ms) && least.is_finite()) {
                    let e = sum.entry(k).or_default();
                    *e = (e.0 + ms.max(0.5 * least), e.1 + 1);
                }
                *self.step_costs.borrow_mut() = sum.into_iter().map(|(k, (ms, n))| (k, ms / n as f64)).collect();
            }
            Ok(Err(_)) => {}
        }
    }

    /// Whether the step costs that cut a pair into slices are measured.
    pub fn step_costs_known(&self) -> bool {
        !self.step_costs.borrow().is_empty()
    }

    /// Realtime: the frame in `slot` follows the last one and nothing will be generated between the two (a cut, a
    /// held frame, a display with no room for an in-between). The pair stage is left out; only the static
    /// protection's counters run, so the frames of later pairs come out as they would have. `generate` writes
    /// nothing until the next `push_slot`. Video mode reads every pair's statistics: there this is `push_slot`.
    pub fn push_slot_idle(&mut self, gpu: &Gpu, slot: usize) -> Result<PushInfo> {
        if self.opts.mode != TexMode::Realtime {
            return self.push_slot(gpu, slot);
        }
        anyhow::ensure!(self.has_input(slot), "bad input slot {slot}");
        self.flush_slices();
        let mut steps = self.converted(gpu, slot);
        let prev = self.slots.last().copied();
        self.slots.push(slot);
        if self.slots.len() > 3 {
            self.slots.remove(0);
        }
        self.n_pushed += 1;
        self.half_done = false;
        self.encoded = None;
        self.idle = true;
        let Some(prev) = prev else {
            run(gpu, &steps, false);
            return Ok(PushInfo::default());
        };
        steps.extend(self.sess[0].idle_steps(gpu, (prev, &self.ins[prev].1), (slot, &self.ins[slot].1)));
        if !steps.is_empty() {
            run(gpu, &steps, false);
        }
        Ok(PushInfo { ready: false, base_slot: prev, real_replaced: false })
    }

    fn push_slot_ex(
        &mut self,
        gpu: &Gpu,
        slot: usize,
        slices: u32,
        timed: bool,
    ) -> Result<(PushInfo, Option<TimedRun>)> {
        anyhow::ensure!(self.has_input(slot), "bad input slot {slot}");
        self.flush_slices();
        let mut steps = self.converted(gpu, slot);
        let prev = self.slots.last().copied();
        self.slots.push(slot);
        if self.slots.len() > 3 {
            self.slots.remove(0);
        }
        self.n_pushed += 1;
        self.half_done = false;
        self.idle = false;
        let Some(prev) = prev else {
            run(gpu, &steps, false);
            return Ok((PushInfo::default(), None));
        };
        match self.opts.mode {
            TexMode::Realtime => {
                // a slot pushed twice in a row was rewritten in between: what was made of it is of the old frame
                let carried = self.encoded == Some(prev) && prev != slot;
                steps.extend(self.pair_steps_from(gpu, 0, prev, slot, carried));
                self.encoded = Some(slot);
                let run =
                    if slices > 1 { self.submit_sliced(gpu, &steps, slices, timed) } else { run(gpu, &steps, timed) };
                Ok((PushInfo { ready: true, base_slot: prev, real_replaced: false }, run))
            }
            TexMode::Video => {
                if self.sess.len() == 3 {
                    self.order.rotate_left(1);
                } else {
                    self.order.swap(1, 2);
                }
                let sn = self.order[2];
                steps.extend(self.pair_steps(gpu, sn, prev, slot));
                let run = run(gpu, &steps, timed);
                self.stats.rotate_left(1);
                self.stats[2] = PairStats::default();
                self.hist.push_back(PairStats::default());
                while self.hist.len() > HIST {
                    self.hist.pop_front();
                }
                if let Some(sc) = &self.scratch {
                    let key = PairKey { generation: self.generation.clone(), sequence: self.n_pushed };
                    self.pending =
                        Some(PendingPairStats { key, run: gmhs::pair_stats_begin(gpu, &self.sess[sn], sc)? });
                }
                let ready = self.slots.len() >= 3;
                Ok((PushInfo { ready, base_slot: if ready { self.slots[0] } else { slot }, real_replaced: false }, run))
            }
        }
    }
    /// Take the pending statistics readback (Video + cadence); the caller awaits `finish` and passes the result to
    /// `set_stats`.
    pub fn take_stats(&mut self) -> Option<PendingPairStats> {
        self.pending.take()
    }
    pub fn has_pending_stats(&self) -> bool {
        self.pending.is_some()
    }
    /// Ignore completions from another generation or a pair that has left history.
    pub fn set_stats(&mut self, st: FinishedPairStats) {
        if !Rc::ptr_eq(&st.key.generation, &self.generation) {
            return;
        }
        let Some(age) = self.n_pushed.checked_sub(st.key.sequence) else { return };
        if age >= self.hist.len() as u64 {
            return;
        }
        let i = self.hist.len() - 1 - age as usize;
        self.hist[i] = st.stats;
        if age < self.stats.len() as u64 {
            let i = self.stats.len() - 1 - age as usize;
            self.stats[i] = st.stats;
        }
    }
    /// Native convenience: block for the pending statistics.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resolve_stats(&mut self, gpu: &Gpu) -> Result<()> {
        if let Some(run) = self.pending.take() {
            gpu.wait_idle()?;
            let st = pollster::block_on(run.finish())?;
            self.set_stats(st);
        }
        Ok(())
    }
    fn retime_for(&self, t: f32) -> Option<Retime> {
        if self.opts.mode != TexMode::Video || self.scratch.is_none() || self.slots.len() < 3 {
            return None;
        }
        cadence_retime(&self.hist, &self.order, t)
    }
    /// Cadence: the current pair is a held drawing, by its statistics.
    pub fn held(&self) -> bool {
        self.scratch.is_some()
            && self.hist.len() >= 2
            && self.hist.get(self.hist.len() - 2).is_some_and(|s| !s.cut && s.changed < STEP_MIN)
    }
    /// Whether the real slot of the current interval is replaced by a synthesised frame (Video + cadence).
    pub fn real_replaced(&self) -> bool {
        self.retime_for(0.0).is_some()
    }
    /// The cadence decision for phase `t` (diagnostics).
    pub fn retime(&self, t: f32) -> Option<Retime> {
        self.retime_for(t)
    }
    /// GPU time (ms, timestamp queries) of one more generated frame of the current pair, written to output slot `out`:
    /// the render alone with linear_t or `SessionExt::renders_middle`, else the t-dependent network plus the render.
    /// None before a pair exists or in video mode.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn frame_cost_ms(&self, gpu: &Gpu, out: usize) -> Option<f64> {
        if self.opts.mode != TexMode::Realtime {
            return None;
        }
        Some(gpu.gpu_time_ms_n(&self.last_mid_steps(gpu, out)?, 5))
    }

    /// One more in-between of the last two frames pushed into output slot `out`, to run for its GPU time: the render
    /// alone with linear_t or `SessionExt::renders_middle`, else the t-dependent network and the render. In video mode
    /// the steps of the newest pair's context, which cost the same. None before two pushes.
    pub fn last_mid_steps(&self, gpu: &Gpu, out: usize) -> Option<Vec<Step>> {
        if self.slots.len() < 2 || !self.has_output(out) {
            return None;
        }
        self.flush_slices();
        let s = &self.sess[0];
        let (sa, sb) = (self.slots[self.slots.len() - 2], self.slots[self.slots.len() - 1]);
        let (a, b, o) = ((sa, &self.ins[sa].1), (sb, &self.ins[sb].1), (out, &self.outs[out].1));
        let mut steps = if s.is_fast() && self.opts.linear_t {
            vec![s.render_tex_step(gpu, a, b, o, Some(0.5))]
        } else if s.is_fast() {
            s.mid_steps_fast(gpu, a, b, o)
        } else {
            s.mid_steps(gpu, out, o.1)
        };
        self.repair_pan(gpu, &mut steps, 0, (sa, sb), out, 0.5);
        Some(steps)
    }
    /// The input and output slots of `other`, a generator of the same frame size: a rebuilt generator keeps the
    /// host's textures under the same slot numbers.
    pub fn take_slots(&mut self, other: &mut GenTex) {
        other.flush_slices();
        self.ins = std::mem::take(&mut other.ins);
        self.outs = std::mem::take(&mut other.outs);
        self.in_slots = std::mem::take(&mut other.in_slots);
        self.out_slots = std::mem::take(&mut other.out_slots);
        // what was made of the frames in the slots goes with them
        if other.hdr.is_some() {
            self.hdr = other.hdr.take();
            for s in &mut self.sess {
                s.hdr = self.hdr.clone();
            }
        }
    }

    /// HDR frames: what the generator does with them.
    pub fn frames_report(&self) -> Option<crate::FramesReport> {
        self.hdr.as_ref().map(|h| h.report())
    }

    /// HDR frames: the conversion of the frame a push takes, unless the classifier made it.
    fn converted(&self, gpu: &Gpu, slot: usize) -> Vec<Step> {
        self.hdr.as_ref().and_then(|h| h.convert_new(gpu, slot, &self.ins[slot].1)).into_iter().collect()
    }

    /// The views the classifier reads of the pair (`previous`, `slot`): of HDR frames the analysis views, the new
    /// frame's made now.
    pub fn classify_views(&self, gpu: &Gpu, previous: usize, slot: usize) -> [wgpu::TextureView; 2] {
        let Some(h) = &self.hdr else { return [self.ins[previous].1.clone(), self.ins[slot].1.clone()] };
        gpu.replay(&[h.convert_ahead(gpu, slot, &self.ins[slot].1)]);
        [h.analysis(gpu, previous, &self.ins[previous].1), h.analysis(gpu, slot, &self.ins[slot].1)]
    }

    /// Frames pushed since the last reset that the generator still holds.
    pub fn frames_held(&self) -> usize {
        self.slots.len()
    }

    /// The pair stage over the last two frames pushed and the work once a pair before its first in-between (the
    /// t-dependent network at the middle with linear_t or `SessionExt::renders_middle`, with the stage of
    /// `NetOpts::motion_fix`), to run again for its GPU time; None before two pushes.
    pub fn last_pair_steps(&self, gpu: &Gpu) -> Option<Vec<Step>> {
        let mut steps = self.last_pair_rerun(gpu)?;
        let s = &self.sess[0];
        if (s.is_fast() && self.opts.linear_t) || (!s.is_fast() && s.renders_middle()) {
            steps.extend(s.mid_map_steps_half(gpu));
        }
        Some(steps)
    }

    /// What a source frame costs over the last two frames pushed, to run again for its GPU time: the pair stage, the
    /// t-dependent network (once a pair with linear_t or `SessionExt::renders_middle`, else with every frame) and
    /// `frames` in-betweens written to output slot `out` (one at x2). Realtime mode only; None before two pushes.
    pub fn last_source_frame_steps(&self, gpu: &Gpu, out: usize, frames: u32) -> Option<Vec<Step>> {
        let n = self.slots.len();
        if n < 2 || self.opts.mode != TexMode::Realtime || !self.has_output(out) {
            return None;
        }
        let (sa, sb) = (self.slots[n - 2], self.slots[n - 1]);
        let mut steps = self.last_pair_rerun(gpu)?;
        let s = &self.sess[0];
        let (a, b, o) = ((sa, &self.ins[sa].1), (sb, &self.ins[sb].1), (out, &self.outs[out].1));
        let linear = s.is_fast() && self.opts.linear_t;
        if linear || (!s.is_fast() && s.renders_middle()) {
            steps.extend(s.mid_map_steps_half(gpu));
        }
        if !linear {
            s.set_t(gpu, 0.5);
        }
        for _ in 0..frames {
            if linear {
                steps.push(s.render_tex_step(gpu, a, b, o, Some(0.5)));
            } else if s.is_fast() {
                steps.extend(s.mid_steps_fast(gpu, a, b, o));
            } else {
                steps.extend(s.mid_steps(gpu, out, o.1));
            }
            self.repair_pan(gpu, &mut steps, 0, (sa, sb), out, 0.5);
        }
        Some(steps)
    }

    /// GPU time (ms) of the pair stage for the current pair (realtime mode), measured by running it again.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn pair_cost_ms(&self, gpu: &Gpu) -> Option<f64> {
        if self.opts.mode != TexMode::Realtime || self.slots.len() < 2 {
            return None;
        }
        Some(gpu.gpu_time_ms_n(&self.last_pair_rerun(gpu)?, 3))
    }
    /// The fast render's camera correction of the frames generated from now on: the shift to the camera of the
    /// frame's moment (x, y) and the camera's image motion from A to B (frame pixels); zeros for none.
    pub fn set_camera(&self, cam: [f32; 4]) {
        for s in &self.sess {
            s.camera.set(cam);
        }
    }

    /// `SessionExt::set_contrail_gate` on every session.
    pub fn set_contrail_gate(&self, gpu: &Gpu, on: bool) {
        self.flush_slices();
        for s in &self.sess {
            s.set_contrail_gate(gpu, on);
        }
    }

    /// Synthesise phase `t` of the current interval into output slot `out`. Returns false when nothing was written
    /// (t == 0 without cadence re-timing: the host presents its own source frame).
    pub fn generate(&mut self, gpu: &Gpu, t: f32, out: usize) -> Result<bool> {
        self.generate_ex(gpu, t, out, false).map(|(written, _)| written)
    }

    /// `generate` with the work submitted under timestamp queries: the run to await for its GPU milliseconds; None
    /// without timestamps, when nothing was written, or for a cadence composite (two mids and a mask: not one cost).
    pub fn generate_timed(&mut self, gpu: &Gpu, t: f32, out: usize) -> Result<(bool, Option<TimedRun>)> {
        self.generate_ex(gpu, t, out, true)
    }

    /// The steps of the in-between at `t` of session `si`'s pair of input slots into output `out`: the steps to run
    /// once per pair first (the t = 0.5 maps of `linear_t` or `SessionExt::renders_middle`), then the frame's own.
    fn mid_steps_of(
        &mut self,
        gpu: &Gpu,
        si: usize,
        (sa, sb): (usize, usize),
        t: f32,
        out: usize,
    ) -> (Vec<Step>, Vec<Step>) {
        let s = &self.sess[si];
        let view = &self.outs[out].1;
        if !s.is_fast() {
            let setup = if s.renders_middle() && !self.half_done { s.mid_map_steps_half(gpu) } else { Vec::new() };
            self.half_done = true;
            s.set_t(gpu, t);
            return (setup, s.mid_steps(gpu, out, view));
        }
        let (a, b) = ((sa, &self.ins[sa].1), (sb, &self.ins[sb].1));
        if !self.opts.linear_t {
            s.set_t(gpu, t);
            return (Vec::new(), s.mid_steps_fast(gpu, a, b, (out, view)));
        }
        let setup = if self.half_done { Vec::new() } else { s.mid_map_steps_half(gpu) };
        self.half_done = true;
        (setup, vec![s.render_tex_step(gpu, a, b, (out, view), Some(t))])
    }

    fn generate_ex(&mut self, gpu: &Gpu, t: f32, out: usize, timed: bool) -> Result<(bool, Option<TimedRun>)> {
        anyhow::ensure!(self.has_output(out), "bad output slot {out}");
        self.flush_slices();
        let view = &self.outs[out].1;
        match self.opts.mode {
            TexMode::Realtime => {
                if t <= 0.0 || self.idle {
                    return Ok((false, None));
                }
                anyhow::ensure!(self.slots.len() >= 2, "realtime mode: push two frames first");
                let pair = (self.slots[self.slots.len() - 2], self.slots[self.slots.len() - 1]);
                let (setup, mut steps) = self.mid_steps_of(gpu, 0, pair, t, out);
                self.repair_pan(gpu, &mut steps, 0, pair, out, t);
                Ok((true, gpu.submit_optional_timing(&setup, &steps, timed)))
            }
            TexMode::Video => {
                anyhow::ensure!(self.slots.len() >= 3, "video mode: push three frames first");
                let sc_ = self.order[1];
                match (self.retime_for(t), &self.scratch) {
                    (Some(r), Some(scr)) => {
                        gmhs::composite_frame(
                            gpu,
                            scr,
                            (&self.sess[sc_], t),
                            (&self.sess[r.sess], r.te),
                            (&self.sess[r.sess], r.full),
                            out,
                            view,
                        )?;
                        Ok((true, None))
                    }
                    _ => {
                        if t <= 0.0 {
                            return Ok((false, None));
                        }
                        let pair = (self.slots[0], self.slots[1]);
                        let (setup, mut steps) = self.mid_steps_of(gpu, sc_, pair, t, out);
                        self.repair_pan(gpu, &mut steps, sc_, pair, out, t);
                        Ok((true, gpu.submit_optional_timing(&setup, &steps, timed)))
                    }
                }
            }
        }
    }
}

fn run(gpu: &Gpu, steps: &[Step], timed: bool) -> Option<TimedRun> {
    gpu.submit_optional_timing(&[], steps, timed)
}
