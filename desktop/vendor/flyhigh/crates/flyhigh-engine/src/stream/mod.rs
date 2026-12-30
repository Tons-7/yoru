//! The Stream (ARCHITECTURE.md): source frames with timestamps in, generatable intervals out. It owns the input ring
//! and the output slots, runs the pair stage when a frame arrives (at once in realtime mode, one frame behind in video
//! mode), classifies each pair (scene cut, held frame, motion) and synthesises any phase of the current interval on
//! request. It wraps `GenTex`, the texture-path generator.
pub mod classify;

pub use classify::{Classification, Classifier, Thresholds};

use crate::gen_tex::{FinishedPairStats, GenTex, PendingPairStats, Retime, TexMode, TexOptions};
use crate::gpu::readback::Readback;
use crate::gpu::timing::TimingParts;
use crate::gpu::Release;
use crate::options::Options;
use crate::warp::{CameraWarp, WarpOptions, WarpReport};
use crate::{Blob, Costs, Engine, Gpu, Model, SessionOptions, Step, TimedRun, TuneTable};
use crate::{BudgetTiming, Timing};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

/// What the interval between the previous source frame and this one holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntervalKind {
    /// Ordinary motion: interpolated.
    #[default]
    Motion,
    /// A scene cut: the source frames are shown, nothing in between.
    Cut,
    /// A repeated frame (anime held frames, a paused game): shown as is, counted for the unique-frame rate.
    Hold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// No lookahead: `push` runs the pair (previous, new) and the interval can be generated at once.
    Realtime,
    /// One frame of lookahead: the interval that can be generated starts two frames back; cadence re-timing
    /// (`cadence`) needs this mode.
    Video,
}

/// A pair whose mean per-channel difference (0..1) is above `threshold` is tested for a scene cut.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SceneCut {
    pub threshold: f32,
}

impl Default for SceneCut {
    fn default() -> Self {
        SceneCut { threshold: 0.06 }
    }
}

/// A pair whose mean difference is below `mean` and whose most different cell is below `max` is a held frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HeldFrames {
    pub mean: f32,
    pub max: f32,
}

impl Default for HeldFrames {
    fn default() -> Self {
        // above codec noise on a re-encoded hold (2.5 / 765 and 45 / 765 in cell units)
        HeldFrames { mean: 0.0033, max: 0.06 }
    }
}

/// How source frames with timestamps become generatable intervals (ARCHITECTURE.md); fixed when the stream opens. The
/// session options travel beside them in `Stream::open`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Options)]
#[serde(default, deny_unknown_fields)]
pub struct StreamOptions {
    /// Realtime: no lookahead, the in-betweens of the previous and the newest frame; for games and capture. Video: one
    /// source frame of lookahead (one frame more latency), the interval that can be generated starts two frames back;
    /// cadence re-timing needs it.
    #[option(default = "realtime", values = "realtime, video", c = "mode (0, 1)")]
    pub mode: Mode,
    /// Video mode only. Anime is often drawn on twos (each drawing held for two frames) over a camera pan on every
    /// frame; with cadence on, held elements are re-timed onto a smooth path. Presented frames are then generated, the
    /// real drawings included, except where the model could not match the frames (there the real drawing stays), so
    /// big drawing steps show the generator's softness more often. Needs repair at least 1 (0 is raised to 1).
    #[option(values = "on, off", c = "cadence (0, 1)")]
    pub cadence: bool,
    /// A pair whose mean per-channel difference is above the threshold is a cut when a movement search does not find
    /// its textured tiles in the other frame and the change stands out of the pairs before it; a step of the whole
    /// frame's brightness is a flash. Source frames are shown across both. In video mode with `nearest_source`, a burst
    /// of them (effects redrawn in every frame) is interpolated instead, except a pair that keeps almost nothing of the
    /// frame before. Off disables both checks.
    #[option(values = "off, or a threshold 0 to 1", c = "scene_cut (threshold, 0 = off)")]
    pub scene_cut: Option<SceneCut>,
    /// A pair whose mean difference is below `mean` and whose most different cell is below `max` is a held frame:
    /// shown as is and counted for the unique-frame rate, instead of a still in-between. The first change after a held
    /// frame is then shown as drawn too (animation on twos and threes is not motion), unless cadence re-timing spreads
    /// it. For anime; the defaults 0.0033 and 0.06 stay above codec noise on a re-encoded hold.
    #[option(values = "off, or mean and max thresholds 0 to 1", c = "held_frames (0, 1), held_mean, held_max")]
    pub held_frames: Option<HeldFrames>,
    /// Input slots created up front (more with `add_input`); the Pacer's history says how many a host needs.
    pub inputs: u32,
    /// Output slots created up front (more with `add_output`).
    pub outputs: u32,
}

impl Default for StreamOptions {
    fn default() -> Self {
        StreamOptions {
            mode: Mode::Realtime,
            cadence: false,
            scene_cut: Some(SceneCut::default()),
            held_frames: None,
            inputs: 4,
            outputs: 4,
        }
    }
}

/// An interval the Stream can generate now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interval {
    /// Timestamps of the source frames that bound it (the host's units, as given to `push`).
    pub start_pts: f64,
    pub end_pts: f64,
    /// The input slot of the real frame that starts it; present it unless `real_replaced()` says the cadence
    /// re-timed it.
    pub base: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Push {
    /// None while warming up (realtime: the first frame; video: the first two) and after `push_idle`.
    pub interval: Option<Interval>,
    /// Video + cadence: the pair's statistics are still in flight; take them with `take_stats` (browser) or
    /// `resolve_stats` (native) before the first `generate` of the interval.
    pub stats_pending: bool,
}

/// A frame the host is about to present, for `Stream::warp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    /// A source frame in its input slot (`Generated::SourceIsEnough`, or a held frame or a cut).
    Input(usize),
    /// A generated frame in its output slot.
    Output(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generated {
    /// The output slot holds the frame.
    Written,
    /// Nothing was written: `t` is 0 and the cadence did not re-time the real slot, or (video mode) the interval is a
    /// held frame with nothing to re-time across it, so the host presents its own source frame.
    SourceIsEnough,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamCounters {
    pub pushes: u64,
    pub pairs: u64,
    /// Pairs whose pair stage was left out (`push_idle`).
    #[serde(default)]
    pub pairs_idle: u64,
    pub mids: u64,
    pub retimed: u64,
    pub source_enough: u64,
    pub classified: u64,
    /// Classifications skipped because every readback was still in flight.
    pub classify_busy: u64,
    pub resets: u64,
    /// Frames the camera warp turned.
    #[serde(default)]
    pub warped: u64,
    /// Pairs whose pair stage went out in slices (`set_pair_slices`).
    #[serde(default)]
    pub pairs_sliced: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StreamReport {
    pub mode: Mode,
    pub cadence: bool,
    pub width: u32,
    pub height: u32,
    pub internal_width: u32,
    pub internal_height: u32,
    pub k: u32,
    pub repair: u32,
    pub inputs: usize,
    pub outputs: usize,
    pub pushed: usize,
    pub counters: StreamCounters,
    /// The camera warp's calibration and options; None until the host passes mouse input.
    #[serde(default)]
    pub camera_warp: Option<WarpReport>,
    /// Precise motion in effect: on, or auto that kept it.
    #[serde(default)]
    pub precise_motion: bool,
    /// The pair stage's GPU time the auto settings decided on at the warm-up: its best run, taken as soon as one fit
    /// the budget (on clocks that may still have been coming up) or after the load raised them; NaN without timestamps.
    #[serde(default)]
    pub precise_pair_ms: Option<f64>,
    /// Fine iterations on the lifted level while precise motion is in effect, else 0.
    #[serde(default)]
    pub precise_iterations: u32,
    /// The residual head of the t-dependent network runs (`SessionOptions::refine`, or a stage auto kept without it).
    #[serde(default = "yes")]
    pub refine: bool,
    /// Pixels a side of what static protection tests and keeps (`StaticProtection::cell`: 1, or 2 where the options or
    /// a stage auto kept below one pass without the residual head ask for it), 0 without static protection.
    #[serde(default)]
    pub static_cell: u32,
    /// FH_Anchor in effect (`StaticProtection::anchor`, or less where a stage auto kept below static protection on
    /// 2 x 2 cells gave its hold or all of it up); `Off` without static protection or the fast render.
    #[serde(default = "anchor_off")]
    pub anchor: crate::Anchor,
    /// `SessionOptions::blend` in effect: FH_V1 needs the fast render, video mode keeps soft.
    #[serde(default = "soft")]
    pub blend: crate::Blend,
    /// FH_Pin runs: `SessionOptions::pin` in realtime with the fast render, on a stage with the residual head.
    #[serde(default)]
    pub pin: bool,
    /// FH_Contrail bends the path of the in-betweens: `SessionOptions::contrail` in realtime, with a model that has a
    /// plane of phases.
    #[serde(default)]
    pub contrail: bool,
    /// FH_Crosswind runs: `SessionOptions::crosswind` with the fast render and `linear_t`, on a frame above 128 px on
    /// the short side.
    #[serde(default)]
    pub crosswind: bool,
    /// FH_Vernier runs: `SessionOptions::vernier`, as `crosswind`.
    #[serde(default)]
    pub vernier: bool,
    /// Slices the pair stage of the next push is cut into (`set_pair_slices`), 1 = whole.
    #[serde(default = "one")]
    pub pair_slices: u32,
    /// What each step of the pair stage costs is measured (on the first sliced pair); until then slices are even in
    /// steps.
    #[serde(default)]
    pub slice_costs: bool,
    /// The stream's GPU times as last measured (`measure_costs`, or the latest `gpu_times` brought back, the pair's
    /// with the work once a pair as `Costs` counts it) and the GPU memory it reserves now.
    #[serde(default)]
    pub costs: Costs,
    /// The model that runs (`ModelInfo::name`): of a ladder (`Stream::open_ladder`), the one the auto settings kept.
    #[serde(default)]
    pub model: String,
    /// Its place in the ladder, 0 for the first (and only) model.
    #[serde(default)]
    pub model_index: usize,
    /// HDR frames: their format and encoding as the stream runs them (`SessionOptions::frames`); none for rgba8
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<crate::FramesReport>,
}

/// The GPU times `Stream::gpu_times` has back: the latest pair stage's and in-between's milliseconds (None until the
/// first comes back) and how many of each came back so far, so a host passes each new one to the Pacer's
/// `cost_sample` once. The work once a pair before its first in-between (with `linear_t`, or FlyHighFG2's exact render,
/// the t-dependent network at the middle) runs with that in-between and counts with the pair, as `Costs` has it: an
/// in-between's time is its own (`TimingParts::frame_ms`), so pair + (factor - 1) in-betweens is a source frame's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct GpuTimes {
    pub pair_ms: Option<f64>,
    pub pairs: u64,
    pub mid_ms: Option<f64>,
    pub mids: u64,
}

type TimingWait = Pin<Box<dyn Future<Output = Option<TimingParts>>>>;

/// The timed runs of a stream with `set_gpu_timing` on, pair stages marked true, in the order they went out.
#[derive(Default)]
struct GpuTiming {
    pending: VecDeque<(bool, TimingWait)>,
    times: GpuTimes,
    /// the latest work once a pair before its first in-between (`TimingParts::setup_ms`), which the next pair's time
    /// carries: it runs with that in-between, after the pair's own time came back
    once_ms: f64,
}

/// Timed runs a stream keeps waiting on: a host that never asks holds no more.
const TIMING_PENDING: usize = 16;

/// What `Engine::estimate` and a stream's measured costs are remembered by: the model, the session options but the
/// autotune table, and the stream options.
pub(crate) fn cost_key(model: &Model, session: &SessionOptions, opts: &StreamOptions) -> String {
    let info = model.info();
    let session = SessionOptions { tune: None, ..session.clone() };
    format!("{} {} | {session:?} | {opts:?}", info.name, info.train_step)
}

fn yes() -> bool {
    true
}

fn one() -> u32 {
    1
}

fn soft() -> crate::Blend {
    crate::Blend::Soft
}

fn anchor_off() -> crate::Anchor {
    crate::Anchor::Off
}

/// What the auto settings (`precise_motion`, `k`) need until the warm-up has timed the pair: the cheaper stages to
/// step down to, cheapest last, and the host's mask to write into a rebuilt generator.
struct AutoTiers {
    /// the models of the ladder (`Stream::open_ladder`); each stage names its own
    models: Vec<Model>,
    /// the key of each model's measured costs (`cost_key`), for the one that runs
    cost_keys: Vec<String>,
    rest: VecDeque<Staged>,
    tune: Option<TuneTable>,
    /// `precise_budget_ms` at the source's frame interval
    budget_ms: f64,
    /// the in-betweens a source frame's cost counts
    frames: u32,
    /// precise motion on the frame's own size and the time of the stage it would replace below which it can fit
    /// (`full_bound`): built only once that stage is timed below it
    full: Option<(Staged, f64)>,
    /// the stage the full one is tried from, its model and its time, back when the full one does not fit
    fitted: Option<(GenTex, usize, f64)>,
    /// the key of these options in the device's kept stages (`Gpu::kept_stages`) and the stages they list
    memory: (String, Vec<String>),
    /// the 800-line stage is timed down to the bound of the frame's own size, not only to the budget: on a first
    /// open, where a time at the GPU's idle clocks would fit the budget and keep the frame's own size from ever being
    /// tried; a reopen starts from what a warm-up timed before
    chase_bound: bool,
    mask: std::cell::RefCell<Option<Vec<u8>>>,
}

impl AutoTiers {
    /// The generator of stage `tex` of the ladder's model `m`.
    fn build(&self, gpu: &Gpu, m: usize, tex: TexOptions) -> Result<GenTex> {
        GenTex::new(gpu, self.models[m].blob(), self.models[m].ops(), tex, self.tune.as_ref())
    }
}

/// A stage of a ladder (`Stream::open_ladder`): its model's place and its options.
type Staged = (usize, TexOptions);

/// What `Stream::open_ladder` starts from: precise motion on the frame's own size set aside (`start_tiers`), the
/// stages from the first to build, the key of the device's memory of them, their names and the one it remembers.
struct Plan {
    full: Option<Staged>,
    tiers: VecDeque<Staged>,
    key: String,
    stages: Vec<String>,
    kept: Option<usize>,
}

/// Precise motion on the frame's own size (`SessionOptions::tiers`).
fn is_full(t: &TexOptions) -> bool {
    t.precise && crate::options::precise_full_internal(t.w, t.h) == Some((t.iw, t.ih))
}

/// The stage `Stream::open` builds first and the ones after it, from the stage a warm-up with the same options on the
/// device kept before (`kept`, its index in `tiers`), else from the first; and precise motion on the frame's own size
/// set aside, to try once the 800-line rung is timed below its bound (`full_bound_ms`), unless that comes first.
fn start_tiers(mut tiers: VecDeque<Staged>, kept: Option<usize>) -> (Option<Staged>, VecDeque<Staged>) {
    let first_full = tiers.len() > 1 && is_full(&tiers[0].1);
    match kept.filter(|&i| i < tiers.len()) {
        Some(0) => (None, tiers),
        Some(i) => {
            let first = tiers.pop_front();
            tiers.drain(..i - 1);
            ((first_full && i == 1).then_some(first).flatten(), tiers)
        }
        None => (first_full.then(|| tiers.pop_front()).flatten(), tiers),
    }
}

/// The stages of a ladder of models (`per_model`, each model's own list) in the order the auto search tries them: the
/// larger network first, and at one size the models in their order. A model's own order stays: each stage counts at
/// the smallest network of its model's stages so far. Precise motion on the frame's own size is the first model's only:
/// it is tried after that model's 800-line stage (`start_tiers`), where a later model's would come first.
fn ladder_tiers(per_model: Vec<Vec<TexOptions>>) -> Vec<Staged> {
    if per_model.len() == 1 {
        return per_model.into_iter().flatten().map(|t| (0, t)).collect();
    }
    let mut all = Vec::new();
    for (m, tiers) in per_model.into_iter().enumerate() {
        let mut area = u64::MAX;
        for (i, t) in tiers.into_iter().enumerate() {
            if m > 0 && is_full(&t) {
                continue;
            }
            area = area.min(u64::from(t.iw) * u64::from(t.ih));
            all.push((std::cmp::Reverse(area), m, i, t));
        }
    }
    all.sort_by_key(|&(area, m, i, _)| (area, m, i));
    all.into_iter().map(|(_, m, _, t)| (m, t)).collect()
}

/// The time of the 800-line stage below which precise motion on the frame's own size, `area` times its network's
/// area, can fit `share`: it costs at least the 800-line stage's time times 1 + `PRECISE_FULL_GROWTH` x (`area` - 1).
fn full_bound_ms(share: f64, area: f64) -> f64 {
    share / (1.0 + crate::options::PRECISE_FULL_GROWTH * (area - 1.0))
}

pub struct Stream {
    gen: GenTex,
    opts: StreamOptions,
    classifier: Option<Classifier>,
    pushed: VecDeque<(usize, f64)>,
    next_in: usize,
    counters: StreamCounters,
    warp: Option<CameraWarp>,
    warp_opts: WarpOptions,
    /// The host's protection mask on the warp's blocks, for a warp that starts later.
    host_blocks: std::cell::RefCell<Option<Vec<f32>>>,
    /// The moment each slot shows, in push timestamps: inputs by their own, outputs by their interval and phase.
    in_pts: HashMap<usize, f64>,
    out_pts: HashMap<usize, f64>,
    interval: Option<Interval>,
    auto_tiers: Option<AutoTiers>,
    precise_pair_ms: Option<f64>,
    pair_slices: u32,
    timing: Option<GpuTiming>,
    classifying: Option<Readback<Classification>>,
    cost_key: String,
    costs: Costs,
    /// the place of the running model in the ladder (`open_ladder`) and its name
    model: (usize, String),
    stepping: Option<Stepping>,
    _release: Release,
}

/// What a step of `Stream::warm_up_step` or `Stream::measure_costs_step` did: nothing, as the GPU still has the runs
/// it times (`Waiting`: call again after other work), a piece of work (`Working`), or the last (`Done`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    Waiting,
    Working,
    Done,
}

/// A warm-up or a measurement taken in steps.
enum Stepping {
    WarmUp(Warming),
    Measure(Measuring),
}

struct Warming {
    /// the pair of the stage under timing (`precise_probe`) and its timing
    timing: Option<(Vec<Step>, BudgetTiming)>,
    /// the time to settle on (`precise_settle`), the next step
    settle: Option<f64>,
    ramp: f64,
    /// timed runs on the GPU at once (`BudgetTiming::step`)
    ahead: usize,
    clock: Clock,
}

impl Warming {
    fn new(ahead: usize) -> Warming {
        Warming { timing: None, settle: None, ramp: PRECISE_PROBE_RAMP_MS, ahead, clock: Clock::new() }
    }
}

struct Measuring {
    steps: Vec<Step>,
    timing: BudgetTiming,
    /// the in-between's steps, after the pair's; the pair's time once it is in
    mid: Option<Vec<Step>>,
    pair_ms: f64,
    clock: Clock,
}

/// The clock that times a device without timestamp queries: the process's on native; the browser module has none.
struct Clock {
    #[cfg(not(target_arch = "wasm32"))]
    start: std::time::Instant,
}

impl Clock {
    fn new() -> Clock {
        Clock {
            #[cfg(not(target_arch = "wasm32"))]
            start: std::time::Instant::now(),
        }
    }

    fn ms(&self) -> f64 {
        #[cfg(not(target_arch = "wasm32"))]
        return self.start.elapsed().as_secs_f64() * 1e3;
        #[cfg(target_arch = "wasm32")]
        f64::NAN
    }
}

/// Runs of the pair `precise_probe` asks for in one batch of `Gpu::time_for_budget_ms_async`.
pub const PRECISE_PROBE_RUNS: usize = 5;
/// GPU time of load before the first stage over the budget is given up: a desktop GPU that idled 2 s reaches its
/// clocks after about 300 ms of it. The stages after it find them up.
pub const PRECISE_PROBE_RAMP_MS: f64 = 400.0;

/// `tex` with the stream's mode fields.
fn stream_tex(tex: TexOptions, opts: &StreamOptions) -> TexOptions {
    TexOptions {
        mode: match opts.mode {
            Mode::Realtime => TexMode::Realtime,
            Mode::Video => TexMode::Video,
        },
        cadence: opts.cadence,
        ..tex
    }
}

impl Stream {
    /// `tex` carries the frame size and the network options; `opts.mode` and `opts.cadence` override its mode fields.
    pub fn new(
        gpu: &Gpu,
        blob: &Blob,
        ops: &[Value],
        tex: TexOptions,
        opts: &StreamOptions,
        tune: Option<&TuneTable>,
    ) -> Result<Stream> {
        let tex = stream_tex(tex, opts);
        // the fast render has no nearest-source regions
        let near = tex.near && !tex.fast_render;
        let mut gen = GenTex::new(gpu, blob, ops, tex, tune)?;
        for _ in 0..opts.inputs {
            gen.add_input(gpu);
        }
        for _ in 0..opts.outputs {
            gen.add_output(gpu);
        }
        let classifier = (opts.scene_cut.is_some() || opts.held_frames.is_some()).then(|| {
            Classifier::new(
                gpu,
                Thresholds {
                    cut_mean: opts.scene_cut.map(|c| c.threshold),
                    hold_mean: opts.held_frames.map(|h| h.mean),
                    hold_max: opts.held_frames.map_or(0.0, |h| h.max),
                    // cadence re-timing spreads such a change over the frames it was held for, and needs it as motion
                    step_after_hold: opts.held_frames.is_some() && !opts.cadence,
                    // the real cuts a burst lets through are ghosts as a blend and clean steps with nearest source
                    burst: opts.mode == Mode::Video && near,
                },
            )
        });
        Ok(Stream {
            gen,
            opts: opts.clone(),
            classifier,
            pushed: VecDeque::new(),
            next_in: 0,
            counters: StreamCounters::default(),
            warp: None,
            warp_opts: WarpOptions::default(),
            host_blocks: std::cell::RefCell::new(None),
            in_pts: HashMap::new(),
            out_pts: HashMap::new(),
            interval: None,
            auto_tiers: None,
            precise_pair_ms: None,
            pair_slices: 1,
            timing: None,
            classifying: None,
            cost_key: String::new(),
            costs: Costs::default(),
            model: (0, String::new()),
            stepping: None,
            _release: Release::new(gpu),
        })
    }

    /// The Stream of `model` on `engine` with the session options (ARCHITECTURE.md) (the mode fields come from `opts`):
    /// `open_ladder` with one model.
    pub fn open(engine: &Engine, model: &Model, session: &SessionOptions, opts: &StreamOptions) -> Result<Stream> {
        Stream::open_ladder(engine, std::slice::from_ref(model), session, opts)
    }

    /// The Stream of the first of `models` that keeps the larger network within the budget: under `precise_motion`
    /// auto or `k` auto the warm-up walks the stages of all of them, the larger network first and at one size the
    /// models in their order (`ladder_tiers`), so a later, cheaper model takes over where the first would step below
    /// the size the later one holds. A model's network is built only when the walk reaches one of its stages. Without
    /// the auto settings, the first model. `report().model` names the model that runs. The stage a warm-up kept is
    /// remembered on the device, with a tune cache directory for the next process too, and the next open with the
    /// same models and options starts there.
    pub fn open_ladder(
        engine: &Engine,
        models: &[Model],
        session: &SessionOptions,
        opts: &StreamOptions,
    ) -> Result<Stream> {
        let Plan { full, mut tiers, key, stages, kept } = Stream::plan(engine, models, session, opts)?;
        let (mut m, mut stage) = tiers.pop_front().expect("a session has a pair stage");
        let rung = (m, stage.iw, stage.ih);
        let mut stream = loop {
            let model = &models[m];
            match Stream::new(engine.gpu(), model.blob(), model.ops(), stage, opts, session.tune.as_ref()) {
                Ok(s) => break s,
                // the auto settings step down past a stage the device cannot hold (a network at a 4K frame's own size)
                Err(_) if !tiers.is_empty() => (m, stage) = tiers.pop_front().expect("not empty"),
                Err(e) => return Err(e),
            }
        };
        let cost_keys: Vec<String> = models.iter().map(|model| cost_key(model, session, opts)).collect();
        stream.model = (m, models[m].info().name.clone());
        stream.cost_key = cost_keys[m].clone();
        let fps = if session.source_fps > 0.0 { session.source_fps } else { 60.0 };
        let budget_ms = session.precise_budget_ms * 60.0 / fps;
        let built = (m, stream.gen.opts.iw, stream.gen.opts.ih);
        let full = full.filter(|_| built == rung).and_then(|(fm, t)| {
            stream.full_bound(engine.gpu(), &t, budget_ms).map(|bound| ((fm, stream_tex(t, opts)), bound))
        });
        if !tiers.is_empty() || full.is_some() {
            stream.auto_tiers = Some(AutoTiers {
                models: models.to_vec(),
                cost_keys,
                rest: tiers.into_iter().map(|(m, t)| (m, stream_tex(t, opts))).collect(),
                tune: session.tune.clone(),
                budget_ms,
                frames: session.factor.max(2) - 1,
                full,
                fitted: None,
                memory: (key, stages),
                chase_bound: kept.is_none(),
                mask: std::cell::RefCell::new(None),
            });
        }
        Ok(stream)
    }

    /// The model a stream of the ladder `models` with these options starts on, on this device: of the stage a warm-up
    /// kept here, else the first model (`Engine::estimate_ladder`).
    pub(crate) fn ladder_start(
        engine: &Engine,
        models: &[Model],
        session: &SessionOptions,
        opts: &StreamOptions,
    ) -> Result<usize> {
        let plan = Stream::plan(engine, models, session, opts)?;
        Ok(plan.tiers.front().map_or(0, |&(m, _)| m))
    }

    /// The stages `open_ladder` walks, from the one it starts at, and the device's memory of them.
    fn plan(engine: &Engine, models: &[Model], session: &SessionOptions, opts: &StreamOptions) -> Result<Plan> {
        session.validate()?;
        anyhow::ensure!(!models.is_empty(), "a stream needs a model");
        let per_model = models
            .iter()
            .map(|model| {
                let tiers = session.model_tiers(model.blob());
                // cadence smoothing renders at full resolution, where the protection stays per pixel: the stage that
                // only halves it would cost the same as the one before
                if !opts.cadence {
                    return tiers;
                }
                let mut kept = Vec::new();
                for (i, t) in tiers.iter().enumerate() {
                    if !(t.static_half && i > 0 && !tiers[i - 1].static_half) {
                        kept.push(TexOptions { static_half: false, ..t.clone() });
                    }
                }
                kept
            })
            .collect();
        let tiers: VecDeque<Staged> = ladder_tiers(per_model).into();
        let infos: Vec<_> = models.iter().map(|m| m.info()).collect();
        let key = format!("{:?}|{:?}|{:?}|{}", infos, session, opts.mode, opts.cadence);
        let stages: Vec<String> = tiers.iter().map(|(m, t)| format!("{m} {:?}", stream_tex(t.clone(), opts))).collect();
        let kept = engine.gpu().kept_stage(&key, stages.len());
        let (full, tiers) = start_tiers(tiers, kept);
        Ok(Plan { full, tiers, key, stages, kept })
    }

    pub fn options(&self) -> &StreamOptions {
        &self.opts
    }

    pub fn tex_options(&self) -> &TexOptions {
        &self.gen.opts
    }

    /// The generator underneath, for what this API does not expose yet.
    pub fn gen(&self) -> &GenTex {
        &self.gen
    }

    pub fn gen_mut(&mut self) -> &mut GenTex {
        &mut self.gen
    }

    pub fn add_input(&mut self, gpu: &Gpu) -> usize {
        self.gen.add_input(gpu)
    }

    pub fn add_output(&mut self, gpu: &Gpu) -> usize {
        self.gen.add_output(gpu)
    }

    /// A texture the host owns (its own, or one imported with `interop`) as an input slot of the ring.
    pub fn add_input_texture(&mut self, tex: wgpu::Texture) -> Result<usize> {
        if let Some(c) = &mut self.classifier {
            c.forget_textures();
        }
        if let Some(w) = &mut self.warp {
            w.forget_textures();
        }
        self.gen.add_input_texture(tex)
    }

    /// A texture the host owns (imported with `interop::d3d11_shared_output`, or its own) as an output slot:
    /// the frame size, rgba8unorm, `gen_tex::OUTPUT_USAGE`. The generator writes into it, no copy.
    pub fn add_output_texture(&mut self, tex: wgpu::Texture) -> Result<usize> {
        self.gen.add_output_texture(tex)
    }

    /// Releases input slot `slot`: the engine's own texture, or its hold on an imported one (an import keeps the
    /// memory counted in the process until it is released). The next input added takes the index. Refused while
    /// the stream still reads the slot (one of the last frames pushed); the host keeps the slots it still presents.
    pub fn remove_input(&mut self, gpu: &Gpu, slot: usize) -> Result<()> {
        anyhow::ensure!(
            !self.pushed.iter().any(|(s, _)| *s == slot),
            "input slot {slot} holds a frame the stream still reads"
        );
        self.gen.remove_input(gpu, slot)?;
        self.in_pts.remove(&slot);
        if let Some(c) = &mut self.classifier {
            c.forget_slot(slot);
        }
        if let Some(w) = &mut self.warp {
            w.forget_key(in_key(slot));
        }
        Ok(())
    }

    /// `remove_input` for an output slot; the host keeps the outputs it still presents.
    pub fn remove_output(&mut self, gpu: &Gpu, out: usize) -> Result<()> {
        self.gen.remove_output(gpu, out)?;
        if let Some(w) = &mut self.warp {
            w.forget_key(out_key(out));
        }
        Ok(())
    }

    /// Whether `slot` is an input slot (added and not removed).
    pub fn has_input(&self, slot: usize) -> bool {
        self.gen.has_input(slot)
    }

    /// Whether `out` is an output slot (added and not removed).
    pub fn has_output(&self, out: usize) -> bool {
        self.gen.has_output(out)
    }

    /// Input slots, the removed ones included: slot indices run below it.
    pub fn inputs(&self) -> usize {
        self.gen.ins.len()
    }

    /// Output slots, the removed ones included.
    pub fn outputs(&self) -> usize {
        self.gen.outs.len()
    }

    pub fn input_texture(&self, slot: usize) -> &wgpu::Texture {
        &self.gen.ins[slot].0
    }

    pub fn input_view(&self, slot: usize) -> &wgpu::TextureView {
        &self.gen.ins[slot].1
    }

    pub fn output_texture(&self, slot: usize) -> &wgpu::Texture {
        &self.gen.outs[slot].0
    }

    pub fn output_view(&self, slot: usize) -> &wgpu::TextureView {
        &self.gen.outs[slot].1
    }

    /// The protection mask (`SessionOptions::protection_mask`): one byte per pixel, 0 interpolates, anything else is
    /// taken from the source frames; applies from the next pair. The camera warp keeps the protected pixels in place
    /// and leaves them out of its shift search, from the next source frame.
    pub fn write_mask(&self, gpu: &Gpu, mask: &[u8]) -> Result<()> {
        self.gen.write_mask(gpu, mask)?;
        if let Some(auto) = &self.auto_tiers {
            *auto.mask.borrow_mut() = Some(mask.to_vec());
        }
        let blocks = crate::warp::host_blocks(self.gen.opts.w, self.gen.opts.h, mask);
        if let Some(w) = &self.warp {
            w.set_host_mask(gpu, Some(&blocks));
        }
        *self.host_blocks.borrow_mut() = Some(blocks);
        Ok(())
    }

    /// Frames to push before the first interval can be generated (realtime 2, video 3).
    pub fn warmup(&self) -> usize {
        self.gen.warmup()
    }

    /// The newest pushed frame's slot.
    pub fn last_pushed(&self) -> Option<usize> {
        self.pushed.back().map(|(s, _)| *s)
    }

    /// The slot to write the next source frame into: round robin over the ring, never one the generator still
    /// reads. `in_use` says which slots the host still needs (queued for presentation); with a ring sized by the
    /// Pacer's `history_frames` there is always a free one.
    pub fn next_input(&mut self, in_use: impl Fn(usize) -> bool) -> Option<usize> {
        let n = self.gen.ins.len();
        for i in 0..n {
            let s = (self.next_in + i) % n;
            if self.gen.has_input(s) && !self.pushed.iter().any(|(p, _)| *p == s) && !in_use(s) {
                self.next_in = (s + 1) % n;
                return Some(s);
            }
        }
        None
    }

    /// Classifies the pair (`previous`, `slot`) before it is pushed: the kind the Pacer wants with the frame. None
    /// when the Stream has no classifier or every readback is in flight; the host then takes the pair as motion.
    pub fn classify(&mut self, gpu: &Gpu, previous: usize, slot: usize) -> Option<Readback<Classification>> {
        self.classifier.as_ref()?;
        let [a, b] = self.gen.classify_views(gpu, previous, slot);
        let c = self.classifier.as_mut()?;
        let held = [&self.gen.ins[previous].1, &self.gen.ins[slot].1];
        match c.begin_held(gpu, (previous, &a), (slot, &b), held) {
            Some(r) => {
                self.counters.classified += 1;
                Some(r)
            }
            None => {
                self.counters.classify_busy += 1;
                None
            }
        }
    }

    /// `classify` for a host that cannot hold a readback (the C ABI): the stream keeps it for `classified`. False when
    /// the stream has no classifier or every readback is in flight: the host takes the pair as motion. Refused while
    /// the one begun before is not back: each classification feeds the ones after it.
    pub fn classify_begin(&mut self, gpu: &Gpu, previous: usize, slot: usize) -> Result<bool> {
        anyhow::ensure!(self.classifying.is_none(), "the classification begun before is not back yet (classified)");
        self.classifying = self.classify(gpu, previous, slot);
        Ok(self.classifying.is_some())
    }

    /// The classification `classify_begin` started, once it is back; None while it is still on its way, an error
    /// when none was started. Never waits.
    pub fn classified(&mut self, gpu: &Gpu) -> Option<Result<Classification>> {
        let Some(waiting) = self.classifying.take() else {
            return Some(Err(anyhow::anyhow!("no classification started (classify_begin)")));
        };
        poll_device(gpu);
        match waiting.try_finish() {
            Ok(done) => Some(done),
            Err(waiting) => {
                self.classifying = Some(waiting);
                None
            }
        }
    }

    /// The host wrote the newest source frame into `slot` with timestamp `pts` (its own units, usually media
    /// milliseconds): runs the pair stage.
    pub fn push(&mut self, gpu: &Gpu, slot: usize, pts: f64) -> Result<Push> {
        self.push_ex(gpu, slot, pts, false).map(|(p, _)| p)
    }

    /// `push` with the pair submitted under timestamp queries: the run to await for its GPU milliseconds (the
    /// Pacer's `cost_sample`); None without timestamps, or when no pair ran.
    pub fn push_timed(&mut self, gpu: &Gpu, slot: usize, pts: f64) -> Result<(Push, Option<TimedRun>)> {
        self.push_ex(gpu, slot, pts, true)
    }

    fn push_ex(&mut self, gpu: &Gpu, slot: usize, pts: f64, timed: bool) -> Result<(Push, Option<TimedRun>)> {
        self.not_stepping()?;
        let (info, run) = self.gen.push_slot_sliced(gpu, slot, self.pair_slices, timed || self.timing.is_some())?;
        let run = self.keep_timed(true, run, timed);
        if self.pushed.back().is_some() {
            self.counters.pairs += 1;
        }
        if self.gen.slices_left() > 0 {
            self.counters.pairs_sliced += 1;
        }
        self.note_pushed(gpu, slot, pts);
        let interval = info.ready.then(|| {
            let i = self.pushed.iter().position(|(s, _)| *s == info.base_slot).unwrap_or(0);
            let (base, start_pts) = self.pushed[i];
            let end_pts = self.pushed.get(i + 1).map_or(pts, |(_, p)| *p);
            Interval { start_pts, end_pts, base }
        });
        self.interval = interval;
        Ok((Push { interval, stats_pending: self.gen.has_pending_stats() }, run))
    }

    fn note_pushed(&mut self, gpu: &Gpu, slot: usize, pts: f64) {
        self.counters.pushes += 1;
        if let Some(c) = self.classifier.as_mut() {
            c.pushed(slot);
        }
        self.pushed.push_back((slot, pts));
        while self.pushed.len() > 3 {
            self.pushed.pop_front();
        }
        self.in_pts.insert(slot, pts);
        if let Some(w) = &mut self.warp {
            w.frame(gpu, (in_key(slot), &self.gen.ins[slot].1), pts);
        }
    }

    /// `push` for a frame nothing will be generated before: the Pacer's `wants_pair` said so after `source_frame` (a
    /// cut, a held frame, a factor of 1, a pair the GPU has no time for). The pair stage is left out, which is most
    /// of what a source frame costs; only the static protection's counters run, so later frames come out as they
    /// would have. Until the next push `generate` answers `SourceIsEnough`. In video mode every pair feeds the
    /// cadence statistics: there this is `push`.
    pub fn push_idle(&mut self, gpu: &Gpu, slot: usize, pts: f64) -> Result<Push> {
        self.not_stepping()?;
        if self.opts.mode == Mode::Video {
            return self.push(gpu, slot, pts);
        }
        self.gen.push_slot_idle(gpu, slot)?;
        if self.pushed.back().is_some() {
            self.counters.pairs_idle += 1;
        }
        self.note_pushed(gpu, slot, pts);
        self.interval = None;
        Ok(Push { interval: None, stats_pending: false })
    }

    /// Cuts the pair stage of the pushes from now on into `n` slices of about equal GPU time (1, the default, or 0:
    /// whole), so a host's presents go between them instead of waiting behind the whole pair (ARCHITECTURE.md, Pair
    /// slices; the Pacer's `pair_slices` says how many). `push` submits the first; call `slice` once per display tick,
    /// after the present, for each next one. Anything else run on the stream first submits the slices left (a
    /// `generate`, a push, `reset`, `write_mask`), so every frame comes out as from a whole pair. Realtime mode; video
    /// mode pushes whole. The first sliced pair also measures what each step costs; until then the slices are even in
    /// steps.
    pub fn set_pair_slices(&mut self, n: u32) {
        self.pair_slices = n.max(1);
    }

    pub fn pair_slices(&self) -> u32 {
        self.pair_slices
    }

    /// Submits the next slice of the last pushed pair; the slices left after it, 0 once the pair is all submitted (the
    /// Pacer's `pair_ready` then).
    pub fn slice(&mut self) -> u32 {
        self.gen.slice()
    }

    /// Slices of the last pushed pair not submitted yet.
    pub fn slices_left(&self) -> u32 {
        self.gen.slices_left()
    }

    /// Video + cadence: the pending statistics readback; await `finish` and pass the result to `set_stats`.
    pub fn take_stats(&mut self) -> Option<PendingPairStats> {
        self.gen.take_stats()
    }

    pub fn set_stats(&mut self, st: FinishedPairStats) {
        self.gen.set_stats(st);
    }

    /// Native: block for the pending statistics.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resolve_stats(&mut self, gpu: &Gpu) -> Result<()> {
        self.gen.resolve_stats(gpu)
    }

    /// Whether the real slot of the current interval is replaced by a synthesised frame (video + cadence).
    pub fn real_replaced(&self) -> bool {
        self.gen.real_replaced()
    }

    /// The cadence decision for phase `t` (diagnostics).
    pub fn retime(&self, t: f32) -> Option<Retime> {
        self.gen.retime(t)
    }

    /// Phase `t` of the current interval into output slot `out`.
    pub fn generate(&mut self, gpu: &Gpu, t: f32, out: usize) -> Result<Generated> {
        self.generate_ex(gpu, t, out, false).map(|(g, _)| g)
    }

    /// `generate` with the work submitted under timestamp queries: the run to await for its GPU milliseconds; None
    /// without timestamps, when nothing was written, or for a cadence composite (two mids and a mask).
    pub fn generate_timed(&mut self, gpu: &Gpu, t: f32, out: usize) -> Result<(Generated, Option<TimedRun>)> {
        self.generate_ex(gpu, t, out, true)
    }

    fn interval_is_held(&self) -> bool {
        let end = self.interval.and_then(|i| {
            let at = self.pushed.iter().position(|(s, _)| *s == i.base)?;
            self.pushed.get(at + 1).map(|(s, _)| *s)
        });
        let classified = match (&self.classifier, end) {
            (Some(c), Some(end)) => c.held(end),
            _ => false,
        };
        classified || self.gen.held()
    }

    fn generate_ex(&mut self, gpu: &Gpu, t: f32, out: usize, timed: bool) -> Result<(Generated, Option<TimedRun>)> {
        self.not_stepping()?;
        self.gen.flush_slices();
        // a held interval the cadence does not re-time would only generate copies of the frame the host already has
        let copy = t > 0.0 && self.opts.mode == Mode::Video && self.interval_is_held() && self.gen.retime(t).is_none();
        let cam = self.middle_camera(gpu, t);
        self.gen.set_camera(cam);
        if let Some(w) = &self.warp {
            self.gen.set_contrail_gate(gpu, w.report().on);
        }
        let (written, run) = if copy {
            (false, None)
        } else if timed || self.timing.is_some() {
            self.gen.generate_timed(gpu, t, out)?
        } else {
            (self.gen.generate(gpu, t, out)?, None)
        };
        let run = self.keep_timed(false, run, timed);
        if written {
            if let Some(i) = self.interval {
                self.out_pts.insert(out, i.start_pts + t as f64 * (i.end_pts - i.start_pts));
            }
            if t <= 0.0 {
                self.counters.retimed += 1;
            } else {
                self.counters.mids += 1;
            }
            Ok((Generated::Written, run))
        } else {
            self.counters.source_enough += 1;
            Ok((Generated::SourceIsEnough, run))
        }
    }

    /// `WarpOptions::middles`: the fast render's camera correction for phase `t` of the current interval, zeros when
    /// there is none.
    fn middle_camera(&mut self, gpu: &Gpu, t: f32) -> [f32; 4] {
        if t <= 0.0 || self.opts.mode != Mode::Realtime {
            return [0.0; 4];
        }
        let (Some(i), Some(w)) = (self.interval, self.warp.as_mut().filter(|w| w.options().middles)) else {
            return [0.0; 4];
        };
        match w.decide_middle(gpu, i.start_pts, i.end_pts, t as f64) {
            Some(((cx, cy), (gx, gy))) => [cx as f32, cy as f32, gx as f32, gy as f32],
            None => [0.0; 4],
        }
    }

    /// From now on `push` and `generate` go out under timestamp queries where the device has them, and `gpu_times`
    /// brings the GPU times back without waiting: what a host that cannot await each timed run (`push_timed`,
    /// `generate_timed`) feeds the Pacer's `cost_sample` with. A sliced pair is timed over all its slices; the pair
    /// that measures the slices' costs and a cadence composite are not timed. Off by default.
    pub fn set_gpu_timing(&mut self, on: bool) {
        self.timing = on.then(GpuTiming::default);
    }

    /// The GPU times of the pushes and in-betweens timed so far (`set_gpu_timing`) that have come back; never waits.
    pub fn gpu_times(&mut self, gpu: &Gpu) -> GpuTimes {
        let Some(timing) = &mut self.timing else { return GpuTimes::default() };
        poll_device(gpu);
        let mut cx = Context::from_waker(Waker::noop());
        let (times, once_ms) = (&mut timing.times, &mut timing.once_ms);
        timing.pending.retain_mut(|(pair, wait)| match wait.as_mut().poll(&mut cx) {
            Poll::Pending => true,
            Poll::Ready(parts) => {
                if let Some(p) = parts {
                    if *pair {
                        times.pair_ms = Some(p.total_ms + *once_ms);
                        times.pairs += 1;
                    } else {
                        times.mid_ms = Some(p.frame_ms);
                        times.mids += 1;
                        *once_ms = p.setup_ms.unwrap_or(*once_ms);
                    }
                }
                false
            }
        });
        let times = timing.times;
        if times.pair_ms.is_some() || times.mid_ms.is_some() {
            self.costs = Costs {
                pair_ms: times.pair_ms.or(self.costs.pair_ms),
                mid_ms: times.mid_ms.or(self.costs.mid_ms),
                bytes: self.gen.bytes(),
            };
            gpu.remember_costs(&self.cost_key, self.costs, false);
        }
        times
    }

    /// `run` back to a caller that asked for it (`timed`), else kept for `gpu_times`.
    fn keep_timed(&mut self, pair: bool, run: Option<TimedRun>, timed: bool) -> Option<TimedRun> {
        if timed {
            return run;
        }
        if let (Some(timing), Some(run)) = (&mut self.timing, run) {
            if timing.pending.len() == TIMING_PENDING {
                timing.pending.pop_front();
            }
            timing.pending.push_back((pair, Box::pin(run.finish_parts())));
        }
        None
    }

    /// Measures what the stream costs on its current stage: the GPU time of its pair stage and of one in-between,
    /// on the frames it holds (on warm-up frames when it holds none), by timestamp queries or, on a device without
    /// them, by the host's clock `now` in milliseconds, as the warm-up times the auto settings
    /// (`Gpu::time_for_budget_ms_async`, the first for `PRECISE_PROBE_RAMP_MS` of GPU time so the clocks come up).
    /// The device remembers the result for `Engine::estimate`, with `tune_cache` across runs too, and the report
    /// shows it. About half a second of GPU work; it ends with `reset`, so call it after `warm_up` and before the
    /// first real frame, as a settings screen's benchmark does. NaN times (a device that cannot time) come back None.
    pub async fn measure_costs_async(&mut self, gpu: &Gpu, now: &dyn Fn() -> f64) -> Result<Costs> {
        self.not_stepping()?;
        let (pair, mid) = self.measure_steps(gpu)?;
        let pair_ms = gpu.time_for_budget_ms_async(&pair, PRECISE_PROBE_RUNS, 0.0, PRECISE_PROBE_RAMP_MS, now).await;
        let mid_ms = gpu.time_for_budget_ms_async(&mid, PRECISE_PROBE_RUNS, 0.0, 0.0, now).await;
        Ok(self.measured(gpu, pair_ms, mid_ms))
    }

    /// `measure_costs_async`'s first half, for a host that must not hold the stream while the GPU times come back: the
    /// pair stage and one in-between to time.
    pub fn measure_steps(&mut self, gpu: &Gpu) -> Result<(Vec<Step>, Vec<Step>)> {
        if self.gen.frames_held() < 2 {
            self.warm_up_runs(gpu)?;
        }
        let out = match (0..self.gen.outs.len()).find(|&o| self.gen.has_output(o)) {
            Some(o) => o,
            None => self.gen.add_output(gpu),
        };
        let pair = self.gen.last_pair_steps(gpu);
        let mid = self.gen.last_mid_steps(gpu, out);
        pair.zip(mid).ok_or_else(|| anyhow::anyhow!("no pair to measure"))
    }

    /// Its second half: the times of `measure_steps`' steps (NaN: not measured) into the report and the device's
    /// memory.
    pub fn measured(&mut self, gpu: &Gpu, pair_ms: f64, mid_ms: f64) -> Costs {
        self.reset();
        let measured = |ms: f64| ms.is_finite().then_some(ms);
        self.costs = Costs { pair_ms: measured(pair_ms), mid_ms: measured(mid_ms), bytes: self.gen.bytes() };
        gpu.remember_costs(&self.cost_key, self.costs, true);
        self.costs
    }

    /// `measure_costs` in steps (`measure_costs_step`), as `warm_up_begin` takes the warm-up.
    pub fn measure_costs_begin(&mut self, gpu: &Gpu) -> Result<()> {
        self.not_stepping()?;
        let (pair, mid) = self.measure_steps(gpu)?;
        let timing = gpu.budget_timing(PRECISE_PROBE_RUNS, 0.0, PRECISE_PROBE_RAMP_MS);
        let m = Measuring { steps: pair, timing, mid: Some(mid), pair_ms: f64::NAN, clock: Clock::new() };
        self.stepping = Some(Stepping::Measure(m));
        Ok(())
    }

    /// One step of the measurement `measure_costs_begin` started, bounded as a step of `warm_up_step`; at `Done` the
    /// costs are in (`report().costs`) and remembered, as by `measure_costs`.
    pub fn measure_costs_step(&mut self, gpu: &Gpu) -> Result<Progress> {
        let mut m = match self.stepping.take() {
            Some(Stepping::Measure(m)) => m,
            other => {
                self.stepping = other;
                anyhow::bail!("no measurement begun (measure_costs_begin)");
            }
        };
        let progress = match m.timing.step(gpu, &m.steps, 1, &|| m.clock.ms()) {
            Timing::Waiting => Progress::Waiting,
            Timing::Working => Progress::Working,
            Timing::Done(ms) => {
                if let Some(mid) = m.mid.take() {
                    m.steps = mid;
                    m.pair_ms = ms;
                    m.timing = gpu.budget_timing(PRECISE_PROBE_RUNS, 0.0, 0.0);
                    Progress::Working
                } else {
                    self.measured(gpu, m.pair_ms, ms);
                    return Ok(Progress::Done);
                }
            }
        };
        self.stepping = Some(Stepping::Measure(m));
        Ok(progress)
    }

    /// Native: `measure_costs_async` on the process's clock.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn measure_costs(&mut self, gpu: &Gpu) -> Result<Costs> {
        let start = std::time::Instant::now();
        let now = move || start.elapsed().as_secs_f64() * 1e3;
        pollster::block_on(self.measure_costs_async(gpu, &now))
    }

    /// GPU time of one more generated frame of the current pair (realtime, timestamp queries).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn frame_cost_ms(&self, gpu: &Gpu, out: usize) -> Option<f64> {
        self.gen.frame_cost_ms(gpu, out)
    }

    /// GPU time of the pair stage (realtime, timestamp queries).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn pair_cost_ms(&self, gpu: &Gpu) -> Option<f64> {
        self.gen.pair_cost_ms(gpu)
    }

    /// Compiles every kernel the stream runs before the first real frame: the warm-up pushes and one mid on its own
    /// slots (added when missing), then `reset`. Browsers compile pipelines on first use, which stalls playback; a
    /// host calls this and awaits the queue before playback. With `precise_motion` auto it also settles precise
    /// motion on native (`settle_precise`); in a browser the host awaits `settle_precise` after it.
    pub fn warm_up(&mut self, gpu: &Gpu) -> Result<()> {
        self.not_stepping()?;
        self.warm_up_runs(gpu)?;
        #[cfg(not(target_arch = "wasm32"))]
        if self.auto_tiers.is_some() {
            return pollster::block_on(self.settle_precise(gpu));
        }
        self.reset();
        Ok(())
    }

    /// `precise_motion` auto: measures the precise pair on the warm-up frames and keeps precise motion when it fits
    /// `precise_budget_ms`, else rebuilds the generator with the plain pair stage, the slots and the mask kept, and
    /// warms that up. Ends with `reset`. Nothing to do for the other settings or once settled. `precise_probe` and
    /// `precise_settle` are its two halves, for a host that must not hold the stream while the GPU time comes back.
    /// A device without timestamp queries is timed by the host's clock instead (`Gpu::time_for_budget_ms_async`).
    pub async fn settle_precise(&mut self, gpu: &Gpu) -> Result<()> {
        self.settle_begin(PRECISE_PROBE_RUNS)?;
        loop {
            match self.warm_up_step(gpu)? {
                Progress::Done => return Ok(()),
                Progress::Working => {}
                Progress::Waiting => gpu.gpu_done().await,
            }
        }
    }

    /// `warm_up` in steps, for a host that keeps other streams of the engine, or its own loop, going meanwhile: the
    /// warm-up runs now, then `warm_up_step` until it returns `Done`. Without the auto settings the first step is the
    /// last. The stream is ready for frames once a step returns `Done`, as after `warm_up`, with the same stage kept.
    pub fn warm_up_begin(&mut self, gpu: &Gpu) -> Result<()> {
        self.not_stepping()?;
        self.warm_up_runs(gpu)?;
        if self.auto_tiers.is_none() {
            self.reset();
        }
        self.settle_begin(1)
    }

    /// One step of the warm-up `warm_up_begin` started: a stage's pair taken to be timed, a timed run of it submitted
    /// or found back, a batch of runs applied, or the next stage built from a time. No step waits on the GPU, and
    /// it holds at most one timed run of the stream at a time, so other work submitted between steps waits behind
    /// one pair at most; on a device without timestamp queries a timing step waits for its batch, which the clock has
    /// to see back to back. The longest step builds a stage: tens of milliseconds, more where its kernels are new to
    /// the device (`Gpu::precompile`) and, with autotune, where its convolution shapes are, which it times then.
    /// Until `Done` the stream takes no frames (`push`, `generate` refuse); other streams of the engine take anything
    /// between steps.
    pub fn warm_up_step(&mut self, gpu: &Gpu) -> Result<Progress> {
        let mut w = match self.stepping.take() {
            Some(Stepping::WarmUp(w)) => w,
            None => return Ok(Progress::Done),
            other => {
                self.stepping = other;
                anyhow::bail!("the stream is measuring its costs (measure_costs_step)");
            }
        };
        let progress = self.warming_step(gpu, &mut w)?;
        if progress != Progress::Done {
            self.stepping = Some(Stepping::WarmUp(w));
        }
        Ok(progress)
    }

    /// `settle_precise` in steps (`warm_up_step`), for a host that ran `warm_up` before it, as the browser module does:
    /// a whole batch of timed runs goes out at once, as `settle_precise` sends it. A browser's turn between steps costs
    /// milliseconds, a run at a time would add one to each of the first stage's hundred runs.
    pub fn settle_precise_begin(&mut self) -> Result<()> {
        self.settle_begin(PRECISE_PROBE_RUNS)
    }

    /// The settling of the auto settings in steps, `ahead` timed runs on the GPU at once; nothing to do without them.
    fn settle_begin(&mut self, ahead: usize) -> Result<()> {
        self.not_stepping()?;
        if self.auto_tiers.is_some() {
            self.stepping = Some(Stepping::WarmUp(Warming::new(ahead)));
        }
        Ok(())
    }

    fn warming_step(&mut self, gpu: &Gpu, w: &mut Warming) -> Result<Progress> {
        if let Some(ms) = w.settle.take() {
            self.precise_settle(gpu, ms)?;
            return Ok(if self.auto_tiers.is_some() { Progress::Working } else { Progress::Done });
        }
        if w.timing.is_none() {
            let Some(steps) = self.precise_probe(gpu)? else { return Ok(Progress::Done) };
            let timing = gpu.budget_timing(PRECISE_PROBE_RUNS, self.probe_budget_ms(), w.ramp);
            w.timing = Some((steps, timing));
            w.ramp = 0.0;
        }
        let clock = &w.clock;
        let Some((steps, timing)) = w.timing.as_mut() else { unreachable!("set above") };
        Ok(match timing.step(gpu, steps, w.ahead, &|| clock.ms()) {
            Timing::Waiting => Progress::Waiting,
            Timing::Working => Progress::Working,
            Timing::Done(ms) => {
                w.timing = None;
                w.settle = Some(ms);
                Progress::Working
            }
        })
    }

    /// A warm-up or a measurement in steps owns the stream's slots and plans until it is done.
    fn not_stepping(&self) -> Result<()> {
        anyhow::ensure!(
            self.stepping.is_none(),
            "the stream is warming up or measuring in steps: step it to the end first"
        );
        Ok(())
    }

    /// What a source frame costs on the current stage (the pair stage, the t-dependent network and the in-betweens
    /// of `SessionOptions::factor`, one at x2), to time for `precise_settle` (as `Gpu::time_for_budget_ms_async` times
    /// it against `probe_budget_ms`, with `PRECISE_PROBE_RAMP_MS` for the first stage), after warm-up pushes when the
    /// stream holds none; None when there is nothing to settle.
    pub fn precise_probe(&mut self, gpu: &Gpu) -> Result<Option<Vec<Step>>> {
        let Some(frames) = self.auto_tiers.as_ref().map(|a| a.frames) else { return Ok(None) };
        if self.gen.frames_held() < 2 {
            self.warm_up_runs(gpu)?;
        }
        let out = match (0..self.gen.outs.len()).find(|&o| self.gen.has_output(o)) {
            Some(o) => o,
            None => self.gen.add_output(gpu),
        };
        Ok(self.gen.last_source_frame_steps(gpu, out, frames))
    }

    /// The time to run `precise_probe`'s pair down to, 0 when nothing is left to settle: the budget `precise_settle`
    /// holds it to (`fit_budget_ms`), or lower, on a first open, the bound the frame's own size needs while that may
    /// follow.
    pub fn probe_budget_ms(&self) -> f64 {
        let fit = self.fit_budget_ms();
        let bound = self.auto_tiers.as_ref().filter(|a| a.chase_bound).and_then(|a| a.full.as_ref());
        bound.map_or(fit, |&(_, bound)| bound.min(fit))
    }

    /// The budget `precise_settle` holds the time of `precise_probe`'s pair to, 0 when nothing is left to settle:
    /// `precise_budget_ms` at the source's frame interval, on the full precise stage only `PRECISE_FULL_BUDGET_SHARE`
    /// of it.
    fn fit_budget_ms(&self) -> f64 {
        let share = if is_full(&self.gen.opts) { crate::options::PRECISE_FULL_BUDGET_SHARE } else { 1.0 };
        self.auto_tiers.as_ref().map_or(0.0, |a| a.budget_ms * share)
    }

    /// Settles the auto settings with the GPU time of the pair, `ms` (NaN when the device cannot measure). Within the
    /// budget the stage stays, unless it is the 800-line rung of precise motion and its time is below the bound of the
    /// frame's own size (`full_bound`): that is built and timed next, and kept within its share of the budget. Over
    /// it, the next cheaper stage of `SessionOptions::tiers` is built and timed again (`precise_probe` has its pair):
    /// precise motion with two refinements after three, then the plain stage with two passes and with one, and the
    /// leaner ones after. The cheapest stage stays untimed, and a host that hands it no time goes there at once. A
    /// stage kept on a time is remembered on the device: the next `open` with the same options starts there.
    pub fn precise_settle(&mut self, gpu: &Gpu, ms: f64) -> Result<()> {
        let memory = self.auto_tiers.as_ref().map(|a| a.memory.clone());
        self.settle_on(gpu, ms)?;
        if let (Some((key, stages)), None, true) = (memory, &self.auto_tiers, ms.is_finite()) {
            let kept = format!("{} {:?}", self.model.0, self.gen.opts);
            if let Some(i) = stages.iter().position(|s| *s == kept) {
                gpu.keep_stage(&key, stages.len(), i);
            }
        }
        Ok(())
    }

    fn settle_on(&mut self, gpu: &Gpu, ms: f64) -> Result<()> {
        let budget = self.fit_budget_ms();
        let Some(mut auto) = self.auto_tiers.take() else { return Ok(()) };
        self.precise_pair_ms = Some(ms);
        // NaN does not fit either
        if ms <= budget {
            let full = auto.full.take().filter(|&(_, bound)| ms <= bound).map(|(f, _)| f);
            // a device that cannot hold it keeps the stage that fits
            if let Some((m, Ok(gen))) = full.map(|(m, f)| (m, auto.build(gpu, m, f))) {
                let from = self.model.0;
                let fitted = self.replace_gen(gpu, &auto, gen, m)?;
                auto.fitted = Some((fitted, from, ms));
                self.auto_tiers = Some(auto);
                return Ok(());
            }
            self.reset();
            return Ok(());
        }
        if let Some((back, m, back_ms)) = auto.fitted.take() {
            self.precise_pair_ms = Some(back_ms);
            self.replace_gen(gpu, &auto, back, m)?;
            self.reset();
            return Ok(());
        }
        let next = if ms.is_finite() { auto.rest.pop_front() } else { auto.rest.pop_back() };
        auto.full = None;
        let Some((m, tex)) = next else {
            self.reset();
            return Ok(());
        };
        let gen = auto.build(gpu, m, tex)?;
        self.replace_gen(gpu, &auto, gen, m)?;
        if ms.is_finite() && !auto.rest.is_empty() {
            self.auto_tiers = Some(auto);
        } else {
            self.reset();
        }
        Ok(())
    }

    /// The time of the current stage below which precise motion on the frame's own size (`full`) can fit its share of
    /// `budget_ms` (`full_bound_ms`). None when its largest buffer, the current stage's scaled by the ratio of their
    /// network areas, binds more than the device can.
    fn full_bound(&self, gpu: &Gpu, full: &TexOptions, budget_ms: f64) -> Option<f64> {
        let o = &self.gen.opts;
        let area = f64::from(full.iw * full.ih) / f64::from(o.iw * o.ih);
        let largest = self
            .gen
            .sess
            .iter()
            .flat_map(|s| s.plan_pair.iter().chain(&s.plan_mid))
            .filter_map(|s| match s {
                Step::Compute { meta, .. } => meta
                    .bindings
                    .iter()
                    .filter_map(|b| match b {
                        crate::Binding::Buffer(n) => Some(*n),
                        _ => None,
                    })
                    .max(),
                Step::Copy { .. } => None,
            })
            .max()
            .unwrap_or(0);
        let binding = gpu.device.limits().max_storage_buffer_binding_size;
        let share = budget_ms * crate::options::PRECISE_FULL_BUDGET_SHARE;
        (largest as f64 * area <= binding as f64).then(|| full_bound_ms(share, area))
    }

    /// `gen`, of the ladder's model `m`, in place of the generator, with its slots and the host's mask, warmed up; the
    /// generator it replaces.
    fn replace_gen(&mut self, gpu: &Gpu, auto: &AutoTiers, mut gen: GenTex, m: usize) -> Result<GenTex> {
        gen.take_slots(&mut self.gen);
        if let Some(mask) = auto.mask.borrow().as_deref() {
            gen.write_mask(gpu, mask)?;
        }
        if m != self.model.0 {
            // gpu_times fills a kind not back yet from these: the other network's would be kept under this one's key
            self.costs = Costs::default();
        }
        self.model = (m, auto.models[m].info().name.clone());
        self.cost_key = auto.cost_keys[m].clone();
        let replaced = std::mem::replace(&mut self.gen, gen);
        self.warm_up_runs(gpu)?;
        Ok(replaced)
    }

    /// `warm_up` without its `reset`.
    fn warm_up_runs(&mut self, gpu: &Gpu) -> Result<()> {
        let need = self.warmup();
        let live = |g: &GenTex| (0..g.ins.len()).filter(|&s| g.has_input(s)).collect::<Vec<_>>();
        while live(&self.gen).len() < need {
            self.gen.add_input(gpu);
        }
        let out = match (0..self.gen.outs.len()).find(|&o| self.gen.has_output(o)) {
            Some(o) => o,
            None => self.gen.add_output(gpu),
        };
        for &i in &live(&self.gen)[..need] {
            self.gen.push_slot(gpu, i)?;
        }
        self.gen.take_stats();
        self.gen.generate(gpu, 0.5, out)?;
        Ok(())
    }

    /// A seek, a decoder gap, a new source: forget the frames, keep the plans (and the camera warp's calibration).
    pub fn reset(&mut self) {
        self.counters.resets += 1;
        self.gen.reset_history();
        self.pushed.clear();
        self.interval = None;
        if let Some(c) = &self.classifier {
            c.forget_history();
        }
        if let Some(w) = &mut self.warp {
            w.break_pair();
        }
    }

    /// The camera warp's input (experimental): mouse counts at time `t`, as the game receives them. `t` is on the
    /// clock of `push`'s timestamps, so those must be the frames' arrival times on the host's clock in milliseconds:
    /// the camera warp learns from the two together how many pixels a count turns the picture and how late the
    /// picture shows it. The first call starts the warp; a host that never calls it runs none of it.
    pub fn mouse(&mut self, gpu: &Gpu, t: f64, dx: f64, dy: f64) {
        // it turns 8-bit pictures
        if self.gen.opts.frames.hdr() {
            return;
        }
        let (w, h) = (self.gen.opts.w, self.gen.opts.h);
        let (opts, host) = (self.warp_opts, &self.host_blocks);
        let warp = self.warp.get_or_insert_with(|| {
            let warp = CameraWarp::new(gpu, w, h, opts);
            warp.set_host_mask(gpu, host.borrow().as_deref());
            warp
        });
        warp.mouse(t, dx, dy);
    }

    /// The camera warp's options, at any time: before the first mouse input they wait for the warp to start.
    pub fn set_warp_options(&mut self, gpu: &Gpu, opts: WarpOptions) -> Result<()> {
        opts.validate()?;
        if let Some(w) = &mut self.warp {
            w.set_options(gpu, opts);
        }
        self.warp_opts = opts;
        Ok(())
    }

    pub fn warp_options(&self) -> &WarpOptions {
        &self.warp_opts
    }

    /// Whether the host has the mouse captured (relative input turning a game camera) or released (a cursor on
    /// screen, a menu): released holds the camera warp off at once.
    pub fn set_mouse_captured(&mut self, captured: bool) {
        if let Some(w) = &mut self.warp {
            w.set_captured(captured);
        }
    }

    /// The camera warp, once started by `mouse` (its options, measurements and calibration).
    pub fn camera_warp(&mut self) -> Option<&mut CameraWarp> {
        self.warp.as_mut()
    }

    /// The frame about to be presented at `now` (the clock of `mouse`), turned by the camera motion the mouse made
    /// since the moment it shows, into output slot `out`; present `out` then. False when nothing was written (the warp
    /// is off: no mouse input, a released mouse, a picture that does not follow the mouse, a turn under a quarter
    /// pixel): present the frame as it is. `out` may be the frame's own output slot; once written it is not turned
    /// again (a frame presented twice is turned again from where it came from).
    pub fn warp(&mut self, gpu: &Gpu, frame: Shown, out: usize, now: f64) -> Result<bool> {
        anyhow::ensure!(out < self.gen.outs.len(), "output slot {out} does not exist");
        let Some(w) = self.warp.as_mut() else { return Ok(false) };
        let t_frame = match frame {
            Shown::Input(slot) => self.in_pts.get(&slot),
            Shown::Output(slot) => self.out_pts.get(&slot),
        };
        let Some(&t_frame) = t_frame else { return Ok(false) };
        let Some(shift) = w.decide(gpu, t_frame, now) else { return Ok(false) };
        let dst = (out_key(out), &self.gen.outs[out].1);
        match frame {
            Shown::Input(slot) => {
                anyhow::ensure!(slot < self.gen.ins.len(), "input slot {slot} does not exist");
                w.render_into(gpu, (in_key(slot), &self.gen.ins[slot].1), dst, shift);
            }
            Shown::Output(slot) if slot != out => {
                anyhow::ensure!(slot < self.gen.outs.len(), "output slot {slot} does not exist");
                w.render_into(gpu, (out_key(slot), &self.gen.outs[slot].1), dst, shift);
            }
            Shown::Output(slot) => {
                let turned = w.render_shift(gpu, (out_key(slot), &self.gen.outs[slot].1), shift);
                let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                enc.copy_texture_to_texture(
                    turned.as_image_copy(),
                    self.gen.outs[out].0.as_image_copy(),
                    turned.size(),
                );
                gpu.queue.submit(Some(enc.finish()));
            }
        }
        // `out` now holds a turned frame: turning it again would turn it twice
        self.out_pts.remove(&out);
        self.counters.warped += 1;
        Ok(true)
    }

    pub fn counters(&self) -> &StreamCounters {
        &self.counters
    }

    pub fn report(&self) -> StreamReport {
        let o = &self.gen.opts;
        StreamReport {
            mode: self.opts.mode,
            cadence: self.gen.cadence(),
            width: o.w,
            height: o.h,
            internal_width: o.iw,
            internal_height: o.ih,
            k: o.k,
            repair: o.repair,
            inputs: self.gen.ins.len(),
            outputs: self.gen.outs.len(),
            pushed: self.pushed.len(),
            counters: self.counters.clone(),
            camera_warp: self.warp.as_ref().map(|w| w.report()),
            precise_motion: o.precise,
            precise_pair_ms: self.precise_pair_ms,
            precise_iterations: if o.precise { o.precise_iterations } else { 0 },
            refine: o.refine,
            static_cell: if !o.keep_static {
                0
            } else if o.static_half {
                2
            } else {
                1
            },
            anchor: match (o.keep_static && o.fast_render && o.anchor, o.anchor_hold) {
                (false, _) => crate::Anchor::Off,
                (true, false) => crate::Anchor::Contours,
                (true, true) => crate::Anchor::Hold,
            },
            blend: self.gen.sess[0].blend(),
            pin: self.gen.sess[0].net.pin,
            contrail: self.gen.sess[0].contrail_bends(),
            crosswind: self.gen.sess[0].motion_fix() & 1 != 0,
            vernier: self.gen.sess[0].motion_fix() & 2 != 0,
            model: self.model.1.clone(),
            model_index: self.model.0,
            pair_slices: self.pair_slices,
            slice_costs: self.gen.step_costs_known(),
            costs: Costs { bytes: self.gen.bytes(), ..self.costs },
            frames: self.gen.frames_report(),
        }
    }
}

/// Lets the map callbacks of finished work run, without waiting (native); a lost device is left alone.
fn poll_device(gpu: &Gpu) {
    #[cfg(not(target_arch = "wasm32"))]
    if gpu.lost_reason().is_none() {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = gpu;
}

// Bind-group ids of the camera warp: inputs and outputs in one space.
fn in_key(slot: usize) -> usize {
    2 * slot
}

fn out_key(slot: usize) -> usize {
    2 * slot + 1
}

#[cfg(test)]
mod tests {
    use super::{full_bound_ms, ladder_tiers, start_tiers};
    use crate::gen_tex::TexOptions;
    use crate::{PreciseMotion, SessionOptions};
    use std::collections::VecDeque;

    fn sizes(t: &VecDeque<(usize, TexOptions)>) -> Vec<(bool, u32, u32, u32)> {
        t.iter().map(|(_, t)| (t.precise, t.precise_iterations, t.iw, t.ih)).collect()
    }

    #[test]
    fn the_frames_own_size_waits_for_the_800_line_rung_unless_a_warm_up_kept_it() {
        let o = SessionOptions { precise_motion: PreciseMotion::Auto, ..SessionOptions::new(1920, 1080) };
        let tiers: VecDeque<(usize, TexOptions)> = o.tiers().into_iter().map(|t| (0, t)).collect();
        let all = sizes(&tiers);
        assert_eq!(all[0], (true, 3, 1920, 1056), "the frame's own size is listed first");
        let (full, rest) = start_tiers(tiers.clone(), None);
        assert_eq!(full.map(|(_, f)| (f.iw, f.ih)), Some((1920, 1056)), "set aside");
        assert_eq!(sizes(&rest), all[1..], "the 800-line rung first");
        let (full, rest) = start_tiers(tiers.clone(), Some(0));
        assert!(full.is_none() && sizes(&rest) == all, "kept before: the frame's own size first");
        let (full, rest) = start_tiers(tiers.clone(), Some(1));
        assert!(full.is_some() && sizes(&rest) == all[1..], "kept the rung: it may still go up");
        let (full, rest) = start_tiers(tiers.clone(), Some(3));
        assert!(full.is_none() && sizes(&rest) == all[3..], "kept a lower stage: from there");
        let (full, rest) = start_tiers(tiers, Some(99));
        assert!(full.is_some() && sizes(&rest) == all[1..], "a stage these options do not list is no start");
    }

    #[test]
    fn a_ladder_tries_the_larger_network_first_and_at_one_size_the_models_in_order() {
        let first = SessionOptions { precise_motion: PreciseMotion::Auto, ..SessionOptions::new(1920, 1080) }.tiers();
        let second: Vec<TexOptions> =
            SessionOptions::new(1920, 1080).tiers().into_iter().filter(|t| t.k == 1).collect();
        let one = ladder_tiers(vec![first.clone()]);
        assert!(one.iter().zip(&first).all(|((m, a), b)| *m == 0 && format!("{a:?}") == format!("{b:?}")), "alone");
        let order: Vec<(usize, bool, u32)> =
            ladder_tiers(vec![first.clone(), second.clone()]).iter().map(|(m, t)| (*m, t.precise, t.ih)).collect();
        let precise = first.iter().filter(|t| t.precise).count();
        assert!(order[..precise].iter().all(|&(m, p, _)| m == 0 && p), "the first model's precise motion first");
        let lines: Vec<u32> = order.iter().map(|&(_, _, ih)| ih).collect();
        assert!(lines.windows(2).all(|w| w[0] >= w[1]), "never a larger network after a smaller one: {lines:?}");
        for ih in [480, 352, 264] {
            let at: Vec<usize> = order.iter().filter(|&&(_, p, h)| !p && h == ih).map(|&(m, _, _)| m).collect();
            assert!(!at.is_empty() && at.windows(2).all(|w| w[0] <= w[1]), "{ih} lines: the first model's before");
            assert!(at.contains(&1), "{ih} lines: the second model's stages there too");
        }
        let twice = ladder_tiers(vec![first.clone(), first]);
        assert_eq!(twice.iter().filter(|(m, t)| *m == 1 && t.ih == 1056).count(), 0, "the first model's own size only");
    }

    #[test]
    fn the_frames_own_size_needs_the_rung_below_its_share_by_their_areas() {
        assert_eq!(full_bound_ms(3.0, 1.0), 3.0);
        let area = (1920.0 * 1056.0) / (1408.0 * 800.0);
        assert!((full_bound_ms(3.0, area) - 3.0 / 1.16).abs() < 1e-9, "{}", full_bound_ms(3.0, area));
        assert!(full_bound_ms(3.0, 29.45) < 0.5, "8K: never from an 800-line stage near the budget");
    }
}
