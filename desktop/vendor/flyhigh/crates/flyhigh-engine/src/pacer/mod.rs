//! The Pacer: a pure scheduler between timestamped source frames and display ticks. The host feeds events with its
//! own monotonic clock in milliseconds. It never calls the GPU and never reads a clock, so a recorded trace replays
//! exactly ([`trace`]).
//!
//! Per display tick the host calls [`Pacer::display_tick`], presents `tick.present` (or nothing), generates
//! `tick.generate` through the Stream and reports each with [`Pacer::generated`]. Per source frame, once its kind is
//! known, the host calls [`Pacer::source_frame`], generates the requests it returns (they must go out before the pair
//! changes) and then pushes the frame into the Stream. Costs come in through [`Pacer::cost_sample`].
pub mod control;
pub mod costs;
pub mod display;
pub mod plan;
pub mod queue;
pub mod rate;
pub mod source;
pub mod trace;

use crate::options::Options;
use control::{AutoController, ControlOptions, DropCharge};
use costs::RollingCost;
use display::DisplayEstimator;
pub use display::{DisplayMeasure, DISPLAY_RATES};
use plan::{plan_source_cadence, Kind, Slot, ON_FRAME_STEPS};
pub use queue::Frame;
use queue::{Entry, PresentationQueue, Selection};
use rate::{
    auto_factor_within, fixed_factor_runs, fixed_factor_within, pair_gpu_cost, presentation_delay_ms,
    resolve_output_rate, AutoInputs, FixedCosts, RateInputs, RateStabilizer,
};
pub use rate::{ClampReason, OutputPlan, RateMode, RateState};
use serde::{Deserialize, Serialize};
pub use source::COMMON_VIDEO_RATES;
use source::{target_needs_interpolation, SourceEstimator, REST_INTERVAL_MS};
use std::collections::HashMap;
use trace::{Trace, TraceEvent};

pub use crate::stream::IntervalKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Pair,
    Mid,
    Present,
}

/// A source frame as the host hands it over.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceFrame {
    /// The host's id for the frame (a slot index); comes back in [`Frame::Source`].
    pub id: u32,
    /// Media or capture time in milliseconds.
    pub pts_ms: f64,
    #[serde(default)]
    pub kind: IntervalKind,
    /// The pair's mean cell difference in 0..765 units (`Classification::motion`), for the motion-adaptive factor and
    /// to tell a slow source from one at rest.
    #[serde(default)]
    pub motion: Option<f64>,
    /// Frames the host knows it missed before this one (a coalesced callback): no interpolation across the gap.
    #[serde(default)]
    pub skipped: u32,
}

/// A frame to generate: phase `t` of the pair (`previous`, `current`), wanted on screen at `due_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub previous: u32,
    pub current: u32,
    pub t: f32,
    pub due_ms: f64,
    /// The interval's real slot re-timed (cadence): `t` is 0 and the result replaces the queued source frame. The
    /// Stream may answer that the source is enough; the host then calls [`Pacer::skipped`].
    pub retime: bool,
    /// A probe: generate it even over budget, so its cost sample reaches the controller.
    pub probe: bool,
}

/// What to show on this tick.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Present {
    pub frame: Frame,
    pub due_ms: f64,
    pub late_ms: f64,
    pub mid: bool,
    /// The generated frame was not there in time: this is its anchor instead.
    pub fallback: bool,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Tick {
    pub present: Option<Present>,
    pub generate: Vec<Request>,
    /// The factor in force (for the host's UI).
    pub factor: u32,
    /// Frames skipped on this tick to show the newest due one.
    pub dropped: u32,
}

/// What `low_latency` does with a source whose frames come unevenly (`PacerOptions::uneven_source`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnevenSource {
    /// The least delay; the pictures come as unevenly as the frames.
    #[default]
    Fast,
    /// An even grid, at the delay of the source's long intervals.
    Even,
}

/// What `low_latency` Auto does with a source near half the display's rate (`PacerOptions::half_rate`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HalfRate {
    /// x2 kept, with the in-betweens the display's ticks have room for, at x2's delay.
    #[default]
    Smooth,
    /// x1 kept, the least delay.
    Fast,
}

/// What a frame's `pts` is (`PacerOptions::timestamps`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Timestamps {
    /// The moment the picture shows: a video's media time, the capture time of anything held to its rate.
    #[default]
    Content,
    /// The moment the frame came; the Pacer works out the moment it shows.
    Arrival,
}

/// The Pacer's settings: what to present on a display tick and what to generate for the coming ones. Times in
/// milliseconds, rates in Hz. They may change live (`set_options`); the defaults are tuned on the recorded sessions in
/// `crates/flyhigh-engine/tests/traces/`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Options)]
#[serde(default, deny_unknown_fields)]
pub struct PacerOptions {
    /// How many frames to generate per source frame: a fixed factor (exactly Nx), Auto (as many as the display and
    /// the GPU allow, capped by motion), the display's rate, or a target rate. Auto uses whole factors where the
    /// display runs at a whole multiple of the source rate, else an even grid on the display's ticks (24 fps on 60 Hz
    /// is 60 even pictures, not 48 uneven ones).
    #[option(
        values = "Auto, Factor(n), DisplayHz, Target(fps)",
        c = "mode (0 auto, 1 factor, 2 display Hz, 3 target), factor, target_fps"
    )]
    pub mode: RateMode,
    /// The highest factor Auto may use. Above 8 for displays past 500 Hz.
    #[option(values = "1 to 32")]
    pub max_factor: u32,
    /// Auto capped at this many presentations per second: a strict ceiling, never raised to the 2x floor. With
    /// `limit_to_display` it comes down to a rate the display holds for whole ticks (100 on 180 Hz is 90) unless that
    /// costs over a third. Off = the display's rate.
    #[option(values = "off, or a rate", c = "fps_limit (0 = off)")]
    pub fps_limit: Option<f64>,
    /// Generate one source interval back (the Stream's video mode), so the real slot may still be re-timed.
    #[option(values = "on, off", c = "lookahead (0, 1)")]
    pub lookahead: bool,
    /// The measured refresh rate is a ceiling on the output rate. Off lets the GPU generate above it; the extra frames
    /// are superseded, not dropped.
    #[option(values = "on, off", c = "limit_to_display (0, 1)")]
    pub limit_to_display: bool,
    /// The exact modes use the whole rate of a host that cannot present on every tick, instead of leaving the headroom
    /// (a display's own rate is used whole either way).
    #[option(values = "on, off", c = "fill_display (0, 1)")]
    pub fill_display: bool,
    /// Fraction of the presentation rate Auto's factors, a capped Auto and a host with a present limit may use; the
    /// rest absorbs hitches. A display's own rate and its whole fractions are used exactly (every tick one frame).
    #[option(values = "above 0, up to 1")]
    pub display_headroom: f64,
    /// Fraction of the source interval the GPU may spend per interval; the factor is capped so the measured costs fit.
    /// Auto, a fixed factor and the exact modes all keep to it (Auto to 0.85 / 0.9 of it), so a host that shares the
    /// GPU with a game lowers it to leave the game the rest.
    #[option(values = "0 to 1")]
    pub compute_budget: f64,
    /// The least presentation delay: how far ahead of their arrival source frames are shown, so that their in-betweens
    /// have time to be generated.
    pub delay_floor_ms: f64,
    /// For games and anything driven by a mouse: the presentation delay is the least that still lets the in-betweens
    /// be generated ((1 - 1/N) of a source interval at factor N, plus the measured pair and frame cost and the arrival
    /// jitter beyond what a late in-between can wait) instead of the video window (`delay_floor_ms`). Auto and a fixed
    /// factor only; the exact modes keep their own delay unless `uneven_source` is `Even`. A source slower than 10 fps
    /// leaves the delay where it is.
    #[option(values = "on, off", c = "low_latency (0, 1)")]
    pub low_latency: bool,
    /// With `low_latency`: the share of a source interval its in-betweens and the next source frame take (1 = even).
    /// Less shows the source frame sooner, the in-betweens nearer to it in time and on screen, and a late frame holds
    /// back only itself instead of every frame waiting for the jitter. Frames stay a tick apart (half when polling).
    /// 0 = auto: the source frame 0.6 of a display tick sooner, what a game whose frame times wander takes before its
    /// picture stands 20 ms or more once a second more often. On ticks the tick's own floor keeps that at 1; polled
    /// it saves 1 to 3 ms at 30 to 90 fps. Not the default: it trades evenness for delay.
    #[option(values = "0 (auto), 0.25 to 1")]
    pub spread: f64,
    /// The most presentation delay the controller may grow to (the exact modes may grow to 2500).
    pub delay_max_ms: f64,
    /// How late a frame may still be shown, in output intervals; later ones are dropped for the newest due one.
    pub lateness_intervals: f64,
    /// Pending presentations the queue holds at the least. With `limit_to_display` it holds what the display shows
    /// over the delay, however fast the display; capacity over the delay caps the frames a second in flight, and a
    /// factor that asks for more steps down.
    pub queue_capacity: usize,
    /// Memory of the drop pressure integrator: how long a drop keeps weighing.
    pub pressure_tau_ms: f64,
    /// Pressure that costs Auto one step of factor.
    pub penalty_up: f64,
    /// Pressure that costs two steps at once.
    pub penalty_burst: f64,
    /// The least time between two penalties.
    pub penalty_min_gap_ms: f64,
    /// The most steps Auto may be penalised below its ceiling.
    pub penalty_max: u32,
    /// Clean time (pressure below 0.15) before Auto recovers one step.
    pub recovery_after_ms: f64,
    /// Drops within this window after a host stall are not charged to the GPU.
    pub stall_window_ms: f64,
    /// Stalls per 2 s above which they stop being exempt: that often, the GPU is the cause.
    pub stall_rate_limit: f64,
    /// How long drops stay exempt after a mode change (fullscreen, resize): the reflow stall is not a GPU limit.
    pub settle_ms: f64,
    /// Fewer in-betweens on fast scenes, where they are worth less and cost the same. On a display at a whole multiple
    /// of the source rate the limit rounds up to a factor that lands evenly on its ticks.
    #[option(values = "on, off", c = "motion_adaptive (0, 1)")]
    pub motion_adaptive: bool,
    /// The host's present spacing limit: presentations closer than this are held to it; 0 = none. For a compositor
    /// that stalls on closer presents (the Firefox adapter sets 7 for a canvas that is not `bgra8unorm`).
    pub min_present_interval_ms: f64,
    /// Media seconds per wall second (a player's speed).
    pub playback_rate: f64,
    /// The GPU cost assumed per generated frame until the first measurement. The default fits 848 x 480; scale it
    /// with the output resolution.
    pub mid_cost_seed_ms: f64,
    /// The pair cost assumed until the first measurement.
    pub pair_cost_seed_ms: f64,
    /// The host measures GPU time with timestamp queries; cost probes run only then. Off = the seeds stay.
    #[option(values = "on, off", c = "gpu_timestamps (0, 1)")]
    pub gpu_timestamps: bool,
    /// The host can submit the pair stage in slices between display ticks (`Stream::set_pair_slices`, one
    /// `Stream::slice` a tick), so a present waits behind a slice instead of the whole pair. A pair measured over one
    /// and a half ticks is then cut into slices of about half a tick (`pair_slices`), spread over at most 0.8 of the
    /// source interval and never past the pair's first in-between; its in-betweens are asked for once its last slice
    /// is out (`pair_ready`, at the latest a tick later), and the delay covers the ticks it spans. Not with
    /// `lookahead`.
    #[option(values = "on, off", c = "slice_pair (0, 1)")]
    pub slice_pair: bool,
    /// With `low_latency`, a source whose frames come unevenly, further apart and closer than the display's ticks
    /// explain (a game without a frame limiter). `Fast` keeps the least delay: in-betweens at k / n of each pair, so
    /// a short pair's come close together and a long pair's far apart, and on a pair longer than the delay covers
    /// the screen stands still until its second frame is in. `Even` shows such a source on an even grid: Auto takes
    /// it where its own factors generate and leaves it after five seconds or so of even frames, and on the grid
    /// (Auto's or an exact mode's) the delay covers the wait for the second frame of all but the longest pairs plus
    /// the work, instead of `Fast`'s average interval and the exact modes' video window. The motion then moves at
    /// the source's own pace and the screen seldom stands, for half a source interval to a whole one more delay than
    /// `Fast`. An even source, and one whose frames merely land on the display's ticks, is shown the same either way.
    #[option(values = "Fast, Even", c = "uneven_source (0 fast, 1 even)")]
    pub uneven_source: UnevenSource,
    /// With `low_latency`, Auto for a source near half the display's rate, which wanders over and under the line where
    /// x2 fits the display. `Smooth` keeps x2 while the display has 1.5 ticks a frame (by the steady interval, a second
    /// past it before x2 goes) and asks only for the in-betweens its ticks have room for, at x2's delay (a picture 14
    /// ms old on average for a game wandering around 120 fps on 240 Hz). `Fast` keeps x1 there until the source is as
    /// far under half the rate, 2.5 ticks a frame, for a second: the least delay without leaving Auto under the band (8
    /// ms for that game). A source steady over half the rate is at x1 either way.
    #[option(values = "Smooth, Fast", c = "half_rate (0 smooth, 1 fast)")]
    pub half_rate: HalfRate,
    /// What `pts` is. `Content`: the moment the picture shows, a video's media time and the capture time of anything
    /// held to its rate. `Arrival`: the moment the frame came, for a host that cannot tell whether a game holds a frame
    /// limiter: while the frame times wander the Pacer takes the moment the frame before came as a frame's (such a game
    /// starts each frame as the one before is shown), while they are even the timestamp itself, and moves between the
    /// two over ten frames. Not for content that changes on input (a desktop), whose uneven frames show their own
    /// moment.
    #[option(values = "Content, Arrival", c = "timestamps (0 content, 1 arrival)")]
    pub timestamps: Timestamps,
}

impl Default for PacerOptions {
    fn default() -> Self {
        PacerOptions {
            mode: RateMode::Auto,
            max_factor: 8,
            fps_limit: None,
            lookahead: false,
            limit_to_display: true,
            fill_display: false,
            display_headroom: 0.97,
            compute_budget: DEFAULT_COMPUTE_BUDGET,
            delay_floor_ms: 60.0,
            low_latency: false,
            spread: 1.0,
            delay_max_ms: 180.0,
            lateness_intervals: 3.0,
            queue_capacity: 24,
            pressure_tau_ms: 300.0,
            penalty_up: 1.2,
            penalty_burst: 3.0,
            penalty_min_gap_ms: 500.0,
            penalty_max: 3,
            recovery_after_ms: 6000.0,
            stall_window_ms: 20.0,
            stall_rate_limit: 4.0,
            settle_ms: 1200.0,
            motion_adaptive: true,
            min_present_interval_ms: 0.0,
            playback_rate: 1.0,
            mid_cost_seed_ms: 10.0,
            pair_cost_seed_ms: 4.0,
            gpu_timestamps: true,
            slice_pair: false,
            uneven_source: UnevenSource::Fast,
            half_rate: HalfRate::Smooth,
            timestamps: Timestamps::Content,
        }
    }
}

pub use crate::options::OptionsError;

impl PacerOptions {
    /// The presentation delay a reset starts from: the video floor, or with `low_latency` at most 30 ms.
    pub fn start_delay_ms(&self) -> f64 {
        if self.low_latency {
            self.delay_floor_ms.min(30.0)
        } else {
            self.delay_floor_ms
        }
    }

    pub fn validate(&self) -> Result<(), OptionsError> {
        let err = |field, reason: String| Err(OptionsError { field, reason });
        match self.mode {
            RateMode::Factor(f) if !(1..=rate::MAX_FACTOR).contains(&f) => {
                return err("mode", format!("factor {f} is not 1..={}", rate::MAX_FACTOR))
            }
            RateMode::Target(fps) if rate::target_fps(fps).is_none() => {
                return err("mode", format!("target {fps} is not a positive rate"))
            }
            _ => {}
        }
        if !(1..=rate::MAX_FACTOR).contains(&self.max_factor) {
            return err("max_factor", format!("{} is not 1..={}", self.max_factor, rate::MAX_FACTOR));
        }
        if let Some(l) = self.fps_limit {
            if rate::target_fps(l).is_none() {
                return err("fps_limit", format!("{l} is not a positive rate"));
            }
        }
        if !(self.display_headroom > 0.0 && self.display_headroom <= 1.0) {
            return err("display_headroom", format!("{} is not in (0, 1]", self.display_headroom));
        }
        if !(self.compute_budget > 0.0 && self.compute_budget <= 1.0) {
            return err("compute_budget", format!("{} is not in (0, 1]", self.compute_budget));
        }
        if !(self.spread == 0.0 || (0.25..=1.0).contains(&self.spread)) {
            return err("spread", format!("{} is not 0 (auto) or in [0.25, 1]", self.spread));
        }
        let positive = |v: f64| v.is_finite() && v > 0.0;
        let non_negative = |v: f64| v.is_finite() && v >= 0.0;
        if !non_negative(self.delay_floor_ms) || !non_negative(self.delay_max_ms - self.delay_floor_ms) {
            return err("delay_max_ms", "must be at least delay_floor_ms, both non-negative".into());
        }
        if !non_negative(self.lateness_intervals) {
            return err("lateness_intervals", "must be non-negative".into());
        }
        if self.queue_capacity < 2 {
            return err("queue_capacity", "must hold at least 2 presentations".into());
        }
        for (field, v) in [
            ("pressure_tau_ms", self.pressure_tau_ms),
            ("penalty_up", self.penalty_up),
            ("penalty_burst", self.penalty_burst),
            ("recovery_after_ms", self.recovery_after_ms),
            ("playback_rate", self.playback_rate),
            ("mid_cost_seed_ms", self.mid_cost_seed_ms),
        ] {
            if !positive(v) {
                return err(field, format!("{v} must be positive"));
            }
        }
        for (field, v) in [
            ("penalty_min_gap_ms", self.penalty_min_gap_ms),
            ("stall_window_ms", self.stall_window_ms),
            ("stall_rate_limit", self.stall_rate_limit),
            ("settle_ms", self.settle_ms),
            ("min_present_interval_ms", self.min_present_interval_ms),
            ("pair_cost_seed_ms", self.pair_cost_seed_ms),
        ] {
            if !non_negative(v) {
                return err(field, format!("{v} must be non-negative"));
            }
        }
        Ok(())
    }

    fn control(&self) -> ControlOptions {
        ControlOptions {
            pressure_tau_ms: self.pressure_tau_ms,
            penalty_up: self.penalty_up,
            penalty_burst: self.penalty_burst,
            penalty_min_gap_ms: self.penalty_min_gap_ms,
            penalty_max: self.penalty_max,
            recovery_after_ms: self.recovery_after_ms,
            recovery_below: 0.15,
            stall_window_ms: self.stall_window_ms,
            stall_rate_limit: self.stall_rate_limit,
            strain_threshold: 1.7,
            strain_release_ms: 500.0,
            probe_initial_ms: 2500.0,
            probe_max_ms: 20000.0,
            probe_attempts: 4,
        }
    }

    fn exact_cadence(&self) -> bool {
        self.mode.exact() || (self.mode == RateMode::Auto && self.fps_limit.is_some())
    }
}

/// Exact modes let the delay grow to a whole lookahead interval.
const EXACT_DELAY_MAX_MS: f64 = 2500.0;
/// A factor change is a visible hitch: unforced, it waits until asked this long and `AUTO_HOLD_MS` after the last.
const AUTO_ASK_MS: f64 = 250.0;
/// Source frames in a row that must agree before Auto switches between factors and the exact grid.
const AUTO_GRID_VOTES: u32 = 4;
/// `UnevenSource::Even`: the grid is left after this many even frames in a row (some five seconds of a game): each
/// switch restarts the output and moves the delay, and a game's pace turns even and uneven with the scene.
const UNEVEN_GRID_LEAVE_VOTES: u32 = 240;
/// `UnevenSource::Even`: the share of pairs whose second frame the delay waits for. The rest is the odd long frame:
/// a delay that covered it too would be paid on every frame.
const PAIR_WAIT_SHARE: f64 = 0.95;
/// The delay rises fast while it is this far short of what the in-betweens wait for (`UnevenSource::Even`'s pairs, a
/// slow source's first in-between), since until then they come too late for their ticks; slower, the screen would stand
/// still for a second or more on the way.
const UNEVEN_DELAY_RISE_MS: f64 = 1.0;
const UNEVEN_DELAY_SHORT_MS: f64 = 6.0;
/// The grid needs no 2x: 60 fps on 75 Hz is 75 even pictures at their own media time.
const AUTO_GRID_MIN_RATIO: f64 = 1.15;
const LIMIT_GRID_MIN_SHARE: f64 = 0.66;
const AUTO_HOLD_MS: f64 = 1000.0;
/// Auto at x2 stays there over half the display's rate while the display has this many ticks a source frame (by the
/// steady wall interval, not the fastest one), and an in-between without a tick of its own is not asked for: below
/// it the plain frames show the motion better than a share of them with in-betweens.
const HALF_RATE_TICKS: f64 = 1.5;
/// Over this many ticks a frame the source is well under half the display's rate and Auto's own rule stands: a burst
/// of frames that fast is the source's, not a wander across the line.
const HALF_RATE_TICKS_ABOVE: f64 = 3.0;
/// How long the source must stay past `HALF_RATE_TICKS` (`HALF_RATE_FAST_TICKS`) before Auto leaves x2 (x1) for it: a
/// wandering game crosses it every few frames.
const HALF_RATE_LEAVE_MS: f64 = 1000.0;
/// `HalfRate::Fast` keeps x1 until the display has this many ticks a frame: as far under half its rate as `Smooth`
/// keeps x2 over it.
const HALF_RATE_FAST_TICKS: f64 = 2.5;
/// A fixed factor stepped down under the GPU budget rises again only once the higher one fits this share of the
/// interval: at the budget's edge the measured costs wobble across it every interval.
const FIXED_RISE_SHARE: f64 = 0.8;
/// `PacerOptions::compute_budget` by default.
pub const DEFAULT_COMPUTE_BUDGET: f64 = 0.9;
/// Long enough to describe the scene, not one camera move, so a run of moves keeps one factor.
const MOTION_CEILING_MS: f64 = 3000.0;
/// Longer than any jitter backlog.
const BACKLOG_QUIET_MS: f64 = 500.0;
/// With `low_latency` the delay outweighs one visible skip.
const BACKLOG_FORCE_MS: f64 = 2000.0;
/// With `low_latency` a source slower than 10 fps (`REST_INTERVAL_MS`) is at rest unless this many frames in a row came
/// that slowly and moved (a mean cell difference of `REST_MOTION` or more): a slow game is waited for, while the first
/// frames of a motion after a rest still find the delay they had. Without motion values any source that slow is.
const SLOW_MOVING_FRAMES: u32 = 4;
const REST_MOTION: f64 = 1.0;
/// `spread` 0 shows the source frame this share of a display tick sooner. Measured over 30 to 120 fps on 60 to 240 Hz,
/// on ticks and polled, for a game whose frame times wander: about the most delay saved before the picture stands
/// 20 ms or more once a second more often than at 1; an even source could go further, but the Pacer cannot tell a
/// game's wander from its jitter soon enough.
const SPREAD_AUTO_TICKS: f64 = 0.6;
/// A source frame `spread` would show less than about a tick sooner lands on the same tick: on a full display that
/// little room is the arrival jitter, not room.
const ROOM_SPACINGS: f64 = 0.9;
/// `slice_pair`: a pair up to this many display ticks goes whole; it delays one present by part of a tick.
const SLICE_ABOVE_TICKS: f64 = 1.5;
/// `slice_pair`: a slice's share of a tick, the rest for the tick's present and in-between.
const SLICE_TICK_SHARE: f64 = 0.5;
/// `slice_pair`: the share of a source interval a sliced pair may span, the rest for its in-betweens.
const SLICE_SPAN_SHARE: f64 = 0.8;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counters {
    pub ticks: u64,
    pub sources: u64,
    pub presents: u64,
    pub presented_mids: u64,
    pub presented_sources: u64,
    pub requests: u64,
    /// Frames skipped to show a newer due one, with the display as the ceiling.
    pub drops: u64,
    pub drops_stall_exempt: u64,
    pub drops_settle_exempt: u64,
    /// Frames due before the last presented one (a resynced grid).
    pub stale: u64,
    /// Frames the compositor could not show while generating above the refresh rate.
    pub superseded: u64,
    /// Entries pushed out of a full queue.
    pub evicted: u64,
    /// Queued frames given up unshown: at a reset, at a new mode, or behind a newer frame after a source rate change.
    #[serde(default)]
    pub discarded: u64,
    /// Generated frames that were not there in time (the anchor was shown).
    pub late_fallbacks: u64,
    /// Ticks a due generated frame still on its way was waited for instead of showing its anchor.
    #[serde(default)]
    pub late_waits: u64,
    /// Presents held back by the host's present spacing limit.
    pub held_by_host_limit: u64,
    pub backlog_skips: u64,
    pub cuts: u64,
    pub holds: u64,
    pub stalls: u64,
    pub host_stalls: u64,
    pub probes: u64,
    pub rate_transitions: u64,
    pub rate_plan_resets: u64,
    pub history_breaks: u64,
    pub pairs_skipped_gpu: u64,
    pub resets: u64,
}

/// Everything the Pacer decided and measured.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PacerReport {
    pub display: DisplayMeasure,
    pub display_floor_ms: f64,
    pub display_ready: bool,
    pub source_interval_ms: f64,
    pub source_hz: Option<f64>,
    pub unique_interval_ms: f64,
    pub source_ready: bool,
    pub mode: RateMode,
    pub plan: Option<OutputPlan>,
    pub factor: u32,
    pub penalty: u32,
    pub strain_penalty: u32,
    pub pressure: f64,
    pub strain_pressure: f64,
    pub stall_load: f64,
    pub settle_active: bool,
    pub delay_ms: f64,
    pub late_avg_ms: f64,
    pub late_tail_ms: f64,
    pub motion_avg: f64,
    pub pair_cost_ms: f64,
    pub mid_cost_ms: f64,
    pub present_cost_ms: f64,
    /// Slices the pair stage of the last source frame goes out in (`slice_pair`), 1 = whole.
    #[serde(default)]
    pub pair_slices: u32,
    pub queued: usize,
    /// Source frames a host must keep to serve the presentation delay.
    pub history_frames: u32,
    pub counters: Counters,
}

impl PacerReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug)]
struct Prev {
    id: u32,
    /// These describe the interval ending at this frame.
    interpolate: bool,
    held: bool,
    /// Its length on the schedule clock.
    span_ms: f64,
}

/// `span_ms` is on the schedule clock.
struct SourceInterval {
    prev: Prev,
    cur: Prev,
    sched_t: f64,
    span_ms: f64,
    start_at: f64,
    wall_pair: f64,
    /// When the previous source frame is due, as it was queued.
    prev_due: f64,
    /// The schedule clock's step on this frame where it did not take the timestamp's (`stamp_jumped`).
    clock_step: Option<f64>,
}

/// A held interval next to a moving one gets in-betweens too: re-timing spreads the change over the held frames.
fn interpolates_back(p2: Prev, prev: Prev, cur: Prev) -> bool {
    prev.interpolate || (prev.held && (cur.interpolate || p2.interpolate))
}

#[derive(Debug, Clone)]
struct Job {
    requests: Vec<Request>,
    next: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trigger {
    Tick,
    Poll,
}

#[derive(Debug, Clone, Copy)]
enum Pending {
    Mid,
    Retime { source: u32 },
}

#[derive(Debug, Clone)]
pub struct Pacer {
    opts: PacerOptions,
    control_opts: ControlOptions,
    display: DisplayEstimator,
    source: SourceEstimator,
    pair_cost: RollingCost,
    mid_cost: RollingCost,
    present_cost: RollingCost,
    control: AutoController,
    queue: PresentationQueue,
    rate: RateStabilizer,
    last_plan: Option<OutputPlan>,
    gpu_probe_started: Option<f64>,
    gpu_probe_last: f64,
    recording: Option<Trace>,
    grid_next_at: f64,
    grid_phase_ms: f64,
    /// Video mode on the grid: the frame the last interval's final tick landed on, and when; the next plan re-times it.
    grid_end_anchor: Option<(u32, f64)>,
    bridge: bool,
    delay_ms: f64,
    late_avg: f64,
    late_tail_ms: f64,
    late_tail_t: f64,
    motion_avg: f64,
    motion_ceiling: f64,
    motion_ceiling_at: f64,
    factor: u32,
    /// Since when Auto has asked for a higher (true) or a lower factor than the one in use.
    auto_candidate: Option<(bool, f64)>,
    auto_changed_at: f64,
    /// Auto holds x2 over half the display's rate (`half_rate`), asking for in-betweens on the free ticks; since when
    /// the source has been past the bound of `half_rate`.
    half_rate: bool,
    half_rate_past: Option<f64>,
    last_source_due: Option<f64>,
    /// The fixed factor in use under the GPU budget.
    fixed_n: Option<u32>,
    auto_exact: bool,
    auto_exact_votes: u32,
    /// The latest time any event carried: what the report's `settle_active` is judged at before the first tick.
    seen: f64,
    last_tick: Option<f64>,
    last_present_wall: f64,
    /// This tick waits for a generated frame (`worth_waiting`); the present after a wait is off the tick lock.
    waiting: bool,
    last_present_waited: bool,
    polled_at: f64,
    backlog_since: Option<f64>,
    /// Frames in a row that came over `REST_INTERVAL_MS` apart and moved.
    slow_moving: u32,
    last_pts: Option<f64>,
    /// `Timestamps::Arrival`: the timestamp given last, and how much of a frame's own interval its content time lies
    /// before it (0 its own, 1 the frame before's).
    last_given_pts: Option<f64>,
    arrival_share: f64,
    prev: Option<Prev>,
    prev2: Option<Prev>,
    job: Option<Job>,
    /// `slice_pair`: the slices of the pair the last source frame closed, and the ticks its in-betweens wait for
    /// `pair_ready`.
    slices: u32,
    held_ticks: Option<u32>,
    next_request: u64,
    pending: HashMap<u64, Pending>,
    /// Output frames in the queue that stand for a source frame (its re-timed slot), not in-betweens.
    stand_ins: std::collections::HashSet<Frame>,
    counters: Counters,
}

impl Pacer {
    pub fn new(opts: &PacerOptions) -> Result<Pacer, OptionsError> {
        opts.validate()?;
        let control_opts = opts.control();
        let mut source = SourceEstimator::new();
        source.set_playback_rate(opts.playback_rate);
        Ok(Pacer {
            opts: opts.clone(),
            control_opts,
            display: DisplayEstimator::new(opts.min_present_interval_ms),
            source,
            pair_cost: RollingCost::default(),
            mid_cost: RollingCost::default(),
            present_cost: RollingCost::default(),
            control: AutoController::new(0.0, &control_opts),
            queue: PresentationQueue::new(opts.queue_capacity),
            rate: RateStabilizer::default(),
            last_plan: None,
            gpu_probe_started: None,
            gpu_probe_last: f64::NEG_INFINITY,
            recording: None,
            grid_next_at: 0.0,
            grid_phase_ms: 0.0,
            grid_end_anchor: None,
            bridge: false,
            delay_ms: opts.start_delay_ms(),
            late_avg: 0.0,
            late_tail_ms: 0.0,
            late_tail_t: 0.0,
            motion_avg: 0.0,
            motion_ceiling: 0.0,
            motion_ceiling_at: f64::NEG_INFINITY,
            factor: 2,
            auto_candidate: None,
            auto_changed_at: f64::NEG_INFINITY,
            half_rate: false,
            half_rate_past: None,
            last_source_due: None,
            fixed_n: None,
            auto_exact: false,
            auto_exact_votes: 0,
            seen: f64::NEG_INFINITY,
            last_tick: None,
            last_present_wall: f64::NEG_INFINITY,
            waiting: false,
            last_present_waited: false,
            polled_at: f64::NEG_INFINITY,
            backlog_since: None,
            slow_moving: 0,
            last_pts: None,
            last_given_pts: None,
            arrival_share: 0.0,
            prev: None,
            prev2: None,
            job: None,
            slices: 1,
            held_ticks: None,
            next_request: 1,
            pending: HashMap::new(),
            stand_ins: std::collections::HashSet::new(),
            counters: Counters::default(),
        })
    }

    pub fn options(&self) -> &PacerOptions {
        &self.opts
    }

    /// Changes options live. A new mode restarts the controller and the output grid (queued frames drain).
    pub fn set_options(&mut self, now: f64, opts: &PacerOptions) -> Result<(), OptionsError> {
        self.log(TraceEvent::Options { t: now, options: Box::new(opts.clone()) });
        opts.validate()?;
        let mode_changed = opts.mode != self.opts.mode || opts.fps_limit != self.opts.fps_limit;
        self.opts = opts.clone();
        self.control_opts = opts.control();
        self.display.set_host_min_present(opts.min_present_interval_ms);
        self.source.set_playback_rate(opts.playback_rate);
        self.queue.set_capacity(opts.queue_capacity);
        if mode_changed {
            self.control.reset(now, &self.control_opts);
            self.delay_ms = opts.start_delay_ms();
            self.reset_output_cadence(true);
            self.fixed_n = None;
        }
        Ok(())
    }

    /// A seek, a decoder gap, a new source: forget the history, keep the estimators' knowledge of the display.
    pub fn reset(&mut self, now: f64) {
        self.log(TraceEvent::Reset { t: now });
        self.counters.resets += 1;
        self.source.reset();
        self.control.reset(now, &self.control_opts);
        self.reset_output_cadence(true);
        self.queue.reset();
        self.delay_ms = self.opts.start_delay_ms();
        self.late_avg = 0.0;
        self.late_tail_ms = 0.0;
        self.motion_avg = 0.0;
        self.motion_ceiling = 0.0;
        self.motion_ceiling_at = f64::NEG_INFINITY;
        self.auto_candidate = None;
        self.auto_changed_at = f64::NEG_INFINITY;
        self.half_rate = false;
        self.half_rate_past = None;
        self.last_source_due = None;
        self.fixed_n = None;
        self.last_pts = None;
        self.last_given_pts = None;
        self.arrival_share = 0.0;
        self.prev = None;
        self.prev2 = None;
        self.last_present_wall = f64::NEG_INFINITY;
        self.waiting = false;
        self.last_present_waited = false;
        self.backlog_since = None;
        self.slow_moving = 0;
    }

    /// A fullscreen change or a resize. Drops are exempt for `settle_ms` (the reflow stall is not a GPU limit); the
    /// controller and every cost estimate restart, the present cost too, since a host's work per present depends on
    /// the mode.
    pub fn mode_change(&mut self, now: f64) {
        self.log(TraceEvent::ModeChange { t: now });
        self.seen = self.seen.max(now);
        self.control.settle(now, self.opts.settle_ms);
        self.control.reset(now, &self.control_opts);
        self.mid_cost.reset();
        self.pair_cost.reset();
        self.present_cost.reset();
    }

    /// The host's loop stood still for `ms` (the Pacer also infers stalls from tick gaps).
    pub fn host_stall(&mut self, now: f64, ms: f64) {
        self.log(TraceEvent::Stall { t: now, ms });
        self.counters.host_stalls += 1;
        self.control.stall(now);
    }

    /// A measured GPU cost (timestamp queries) of one stage. Returns whether it was taken: samples inside the settle
    /// window after a mode change are not (the reflow inflates them), and a host measuring once should measure again.
    pub fn cost_sample(&mut self, now: f64, stage: Stage, ms: f64) -> bool {
        self.log(TraceEvent::Cost { t: now, stage, ms });
        if !self.control.settled(now) {
            return false;
        }
        match stage {
            Stage::Pair => self.pair_cost.push(ms),
            Stage::Mid => {
                self.mid_cost.push(ms);
                self.gpu_probe_started = None;
            }
            Stage::Present => self.present_cost.push(ms),
        }
        true
    }

    /// The host generated (submitted) the frame of a request.
    pub fn generated(&mut self, _now: f64, request: u64, frame: Frame) {
        self.stand_ins.remove(&frame);
        match self.pending.remove(&request) {
            Some(Pending::Mid) => {
                self.queue.fill(request, frame);
            }
            Some(Pending::Retime { source }) => {
                let replaced = self.queue.replace_source(source, frame);
                if replaced {
                    self.stand_ins.insert(frame);
                }
            }
            None => {}
        }
    }

    /// After `source_frame` and the push of that frame's pair: the requests from the new pair that are due soon, at
    /// once instead of with the next display tick, so their generation starts with the pair. Generate them like a
    /// tick's. A host that does not call it gets them with the next tick.
    pub fn pair_ready(&mut self, now: f64) -> Vec<Request> {
        self.log(TraceEvent::PairReady { t: now });
        self.seen = self.seen.max(now);
        self.held_ticks = None;
        self.drive_job(now)
    }

    /// After `source_frame`: the slices to cut the new pair's stage into (`Stream::set_pair_slices`), 1 = whole. Above
    /// 1 the host submits one slice per display tick after its present and calls `pair_ready` once the last is out;
    /// the pair's in-betweens wait for it (at the latest a tick past the last slice). Always 1 without `slice_pair`.
    pub fn pair_slices(&self) -> u32 {
        self.slices
    }

    /// After `source_frame`: whether anything will be generated from the pair that frame closed. False on a cut, a
    /// held frame, a factor of 1 and a pair the GPU has no time for: the host then hands the frame to the Stream
    /// with `push_idle`, which leaves the pair stage out. With `lookahead` (video mode) every pair is read: true.
    /// A host that samples the pair cost from its own pushes keeps timing a real push now and then: without a fresh
    /// sample an estimate that says the GPU has no time for a pair never comes down.
    pub fn wants_pair(&self) -> bool {
        self.opts.lookahead || self.job.is_some()
    }

    /// The Stream answered that the source frame is enough for a request (a re-time that was not needed).
    pub fn skipped(&mut self, request: u64) {
        if let Some(Pending::Mid) = self.pending.remove(&request) {
            self.queue.resolve_fallback(request);
        }
    }

    pub fn report(&self) -> PacerReport {
        let wall_pair = self.source.wall_pair_ms();
        PacerReport {
            display: self.display.measure(),
            display_floor_ms: self.display.floor_ms(),
            display_ready: self.display.ready(),
            source_interval_ms: self.source.decoded_ms(),
            source_hz: self.source.source_hz(),
            unique_interval_ms: self.source.unique_ms(),
            source_ready: self.source.ready(),
            mode: self.opts.mode,
            plan: self.last_plan.clone(),
            factor: self.factor,
            penalty: self.control.durable_penalty(),
            strain_penalty: self.control.strain_penalty(),
            pressure: self.control.pressure(),
            strain_pressure: self.control.strain_pressure(),
            stall_load: self.control.stall_load(),
            settle_active: !self.control.settled(self.seen),
            delay_ms: self.delay_ms(),
            late_avg_ms: self.late_avg,
            late_tail_ms: self.late_tail_ms,
            motion_avg: self.motion_avg,
            pair_cost_ms: self.pair_cost.value(),
            mid_cost_ms: self.mid_cost.value(),
            present_cost_ms: self.present_cost.value(),
            pair_slices: self.slices,
            queued: self.queue.len(),
            history_frames: (self.delay_ms / wall_pair.max(1.0)).ceil() as u32 + 3,
            counters: self.counters.clone(),
        }
    }

    /// Records every call from now on into a `trace v1` named after `host`, with the options in force: the session a
    /// bug report needs, replayable bit for bit (`trace::replay`, `flyhigh-dev replay`).
    pub fn record(&mut self, host: &str) {
        let mut t = Trace::new(host);
        t.options = Some(self.opts.clone());
        self.recording = Some(t);
    }

    /// The recording so far (None when `record` was not called).
    pub fn trace(&self) -> Option<&Trace> {
        self.recording.as_ref()
    }

    /// Ends the recording and hands it over.
    pub fn stop_recording(&mut self) -> Option<Trace> {
        self.recording.take()
    }

    fn log(&mut self, e: TraceEvent) {
        if let Some(t) = &mut self.recording {
            t.events.push(e);
        }
    }

    pub fn counters(&self) -> &Counters {
        &self.counters
    }

    pub fn factor(&self) -> u32 {
        self.factor
    }

    pub fn penalty(&self) -> u32 {
        self.control.penalty()
    }

    /// How long after its arrival a source frame is due. On the timestamp clock (`UnevenSource::Even` on the grid)
    /// the average: the clock runs through the frame that came soonest, and the others come later against it.
    pub fn delay_ms(&self) -> f64 {
        if self.stamped() {
            (self.delay_ms - self.source.stamped_late_ms()).max(0.0)
        } else {
            self.delay_ms
        }
    }

    fn mid_cost(&self) -> f64 {
        self.mid_cost.or(self.opts.mid_cost_seed_ms)
    }

    fn pair_cost(&self) -> f64 {
        self.pair_cost.or(self.opts.pair_cost_seed_ms)
    }

    /// `slice_pair`: the slices a pair over `SLICE_ABOVE_TICKS` ticks takes, `SLICE_TICK_SHARE` of a tick each, within
    /// `SLICE_SPAN_SHARE` of the source interval; 1 = whole.
    fn wanted_slices(&self) -> u32 {
        if !self.opts.slice_pair || self.opts.lookahead || !self.display.ready() {
            return 1;
        }
        let tick = self.display.period_ms();
        let pair = self.pair_cost();
        if !pair.is_finite() || pair <= SLICE_ABOVE_TICKS * tick {
            return 1;
        }
        let span = (SLICE_SPAN_SHARE * self.source.wall_ms() / tick).floor().max(2.0);
        (pair / (SLICE_TICK_SHARE * tick)).ceil().clamp(2.0, span) as u32
    }

    /// From the push until the pair is done on the GPU: its cost, or with `slices` one slice a tick.
    fn pair_span_ms(&self, slices: u32) -> f64 {
        if slices > 1 {
            (slices - 1) as f64 * self.display.period_ms() + self.pair_cost() / slices as f64
        } else {
            self.pair_cost()
        }
    }

    fn enqueue(&mut self, e: Entry) {
        if self.queue.enqueue(e).is_some() {
            self.counters.evicted += 1;
            self.counters.drops += 1;
        }
    }

    fn enqueue_source(&mut self, id: u32, at: f64, quiet_skip: bool) {
        self.enqueue(Entry {
            due: at,
            frame: Some(Frame::Source(id)),
            fallback: Frame::Source(id),
            request: None,
            mid: false,
            quiet_skip,
        });
    }

    fn reset_grid(&mut self) {
        self.grid_next_at = 0.0;
        self.grid_phase_ms = 0.0;
        self.grid_end_anchor = None;
    }

    fn reset_output_cadence(&mut self, clear_queue: bool) {
        self.reset_grid();
        self.rate.reset();
        self.last_plan = None;
        self.job = None;
        if clear_queue {
            self.counters.discarded += self.queue.clear() as u64;
            self.pending.clear();
            self.stand_ins.clear();
        }
    }

    fn presentation_target_hz(&self) -> f64 {
        if self.exact() {
            return self.rate.snapshot().and_then(|p| p.output_hz).unwrap_or(0.0);
        }
        // the decoded cadence once known: the arrival average can read x4 of 60 fps as more than 240 Hz
        let iv = if self.source.ready() { self.source.wall_pair_ms() } else { self.source.wall_ms() };
        if iv <= 0.0 {
            return 0.0;
        }
        let hz = self.factor.max(1) as f64 * 1000.0 / iv;
        // over half the display's rate x2 asks only for the in-betweens the ticks have room for
        if self.half_rate {
            hz.min(self.display.measure().capacity_hz)
        } else {
            hz
        }
    }

    /// A frame due n whole ticks after the last waits n ticks after it was shown, so jitter at a tick boundary cannot
    /// hold a picture a tick too long. Not for entries due faster than that, and not for a frame over half a tick
    /// late, more than the quarter-tick jitter the lock allows on either side: held to n ticks, each would fall
    /// further behind.
    fn tick_lock(&self, now: f64, due: Option<usize>) -> Option<usize> {
        // counted from a frame shown late, the lock would hold the next one late too
        if due != Some(0) || !self.display.ready() || self.last_present_waited {
            return due;
        }
        let head = &self.queue.entries()[0];
        let tick = self.display.floor_ms();
        let spacing = head.due - self.queue.last_presented_due();
        let n = (spacing / tick).round();
        let off = spacing - n * tick;
        if !(spacing.is_finite() && (2.0..=8.0).contains(&n) && (-0.1 * tick..=0.25 * tick).contains(&off)) {
            return due;
        }
        let elapsed = ((now - self.last_present_wall) / tick).round();
        due.filter(|_| elapsed >= n || now - head.due > 0.5 * tick)
    }

    /// A generated frame due now but still on its way is worth waiting for while the entry after it is not due yet:
    /// shown late it keeps the motion, its anchor shown now drops it (at x2 the anchor is the next source frame,
    /// early). Ready only on the tick the next entry is due, it still goes first and that entry a tick later.
    fn worth_waiting(&self, now: f64, index: usize) -> bool {
        let e = &self.queue.entries()[index];
        e.frame.is_none() && e.mid && self.display.ready() && now < self.wait_limit(index)
    }

    /// Until when the generated frame at queue `index` is still shown: the slot of the entry after it (an even spacing
    /// past it while the in-betweens are spread unevenly), its own slot while the display is not measured.
    fn wait_limit(&self, index: usize) -> f64 {
        let entries = self.queue.entries();
        let e = &entries[index];
        if !self.display.ready() {
            return e.due;
        }
        let n = self.factor.max(1);
        let even = self.source.wall_ms() / n as f64;
        let spread = self.spread_for(n, self.source.wall_ms());
        let next = entries.get(index + 1).map_or(e.due + spread * even, |n| n.due);
        let stretch = if spread < 1.0 { even } else { 0.0 };
        next.max(e.due) + stretch
    }

    /// Until when generating `request` is still worth it (the host's milliseconds): an in-between reported `generated`
    /// by then is shown, at the latest when the entry after it is due, later than its `due_ms`; after that the anchor
    /// is shown instead. A re-time is worth it until the source frame it replaces is shown, which can be before its
    /// `due_ms`. None once the Pacer no longer waits for it (its anchor was shown, it was dropped or skipped). A host
    /// that saves GPU time drops a request past this, not past its `due_ms`.
    pub fn deadline_ms(&self, request: u64) -> Option<f64> {
        let entries = self.queue.entries();
        match self.pending.get(&request)? {
            Pending::Mid => entries.iter().position(|e| e.request == Some(request)).map(|i| self.wait_limit(i)),
            Pending::Retime { source } => {
                let replaced = Some(Frame::Source(*source));
                entries.iter().find(|e| !e.mid && e.frame == replaced).map(|e| e.due)
            }
        }
    }

    fn backlog_skip(&mut self, now: f64, selection: &Selection) -> bool {
        // on the grid two due frames are its own timing, not a backlog
        if selection.index != Some(0) || selection.due_count < 2 || self.exact() || !self.at_display_rate() {
            self.backlog_since = None;
            return false;
        }
        let since = *self.backlog_since.get_or_insert(now);
        let head = &self.queue.entries()[0];
        let skip = (now - since >= BACKLOG_QUIET_MS && head.quiet_skip)
            || (self.opts.low_latency && now - since >= BACKLOG_FORCE_MS && !head.mid);
        if skip {
            self.backlog_since = None;
        }
        skip
    }

    /// One display tick: what to present now and what to generate for the coming ticks.
    pub fn display_tick(&mut self, now: f64) -> Tick {
        self.log(TraceEvent::Tick { t: now });
        self.seen = self.seen.max(now);
        self.counters.ticks += 1;
        let mut sample = None;
        self.held_ticks = self.held_ticks.and_then(|n| n.checked_sub(1)).filter(|n| *n > 0);
        if let Some(last) = self.last_tick {
            let d = now - last;
            sample = self.display.sample(d);
            if d > 25f64.max(self.display.floor_ms() * 4.0) {
                self.counters.stalls += 1;
                self.control.stall(now);
            } else if self.display.ready() && d > self.display.floor_ms() * 1.5 {
                // a missed vsync is the compositor's, not the GPU's (the stall budget still charges a run of them)
                self.control.stall(now);
            }
        }
        self.last_tick = Some(now);
        self.control.decay(now, self.opts.pressure_tau_ms);
        let (present, dropped) = self.present_due(now, Trigger::Tick);

        let generate = self.drive_job(now);
        if self.opts.mode == RateMode::Auto && self.control.settled(now) {
            if let Some(d) = sample {
                if self.display.floor_ms() < 90.0 {
                    self.control.charge_strain(now, d, self.display.floor_ms(), &self.control_opts);
                }
            }
            self.control.step(now, &self.control_opts);
        }
        Tick { present, generate, factor: self.factor, dropped }
    }

    /// Between ticks, for a host that can present at any moment (tearing, variable refresh): what is due now. Call it
    /// after `generated` and at `next_due_ms`; `display_tick` still runs every tick.
    pub fn poll(&mut self, now: f64) -> Tick {
        self.log(TraceEvent::Poll { t: now });
        self.seen = self.seen.max(now);
        self.polled_at = now;
        // an in-between not yet asked for is not in the queue, and the frame after it must not go out first
        let generate = self.drive_job(now);
        let (present, dropped) = self.present_due(now, Trigger::Poll);
        Tick { present, generate, factor: self.factor, dropped }
    }

    /// For a host that polls: when to poll next unless a frame is generated before (may be past); None when idle.
    pub fn next_due_ms(&self) -> Option<f64> {
        let job = self.job.as_ref().filter(|_| self.held_ticks.is_none());
        let ask = job.and_then(|j| j.requests.get(j.next)).map(|r| r.due_ms - self.request_lead_ms());
        let show = self.queue.entries().first().map(|e| {
            let at = if e.frame.is_none() { self.wait_limit(0) } else { e.due };
            at.max(self.last_present_wall + self.present_gap_ms())
        });
        match (ask, show) {
            (Some(a), Some(s)) => Some(a.min(s)),
            (a, s) => a.or(s),
        }
    }

    fn polling(&self) -> bool {
        self.seen - self.polled_at < 1000.0
    }

    fn present_gap_ms(&self) -> f64 {
        let half_tick = if self.polling() && self.display.ready() { 0.5 * self.display.floor_ms() } else { 0.0 };
        self.opts.min_present_interval_ms.max(half_tick)
    }

    fn least_spacing_ms(&self) -> f64 {
        if self.polling() {
            0.5 * self.display.floor_ms()
        } else {
            self.display.floor_ms()
        }
    }

    fn spread_for(&self, n: u32, interval_ms: f64) -> f64 {
        if !self.opts.low_latency || self.exact() || n < 2 || !self.display.ready() {
            return 1.0;
        }
        let asked = if self.opts.spread > 0.0 { self.opts.spread } else { self.auto_spread(interval_ms) };
        if asked >= 1.0 {
            return 1.0;
        }
        let spacing = self.least_spacing_ms().max(self.opts.min_present_interval_ms);
        let spread = asked.max(n as f64 * spacing / interval_ms).min(1.0);
        if (1.0 - spread) * interval_ms < ROOM_SPACINGS * spacing {
            1.0
        } else {
            spread
        }
    }

    /// `spread` 0: the source frame `SPREAD_AUTO_TICKS` of a tick sooner.
    fn auto_spread(&self, interval_ms: f64) -> f64 {
        (1.0 - SPREAD_AUTO_TICKS * self.display.period_ms() / interval_ms).clamp(0.25, 1.0)
    }

    fn present_due(&mut self, now: f64, trigger: Trigger) -> (Option<Present>, u32) {
        let stale = self.queue.remove_stale();
        self.counters.stale += stale as u64;
        if self.opts.limit_to_display {
            self.counters.drops += stale as u64;
        }
        let target_hz = self.presentation_target_hz();
        let capacity_hz = self.display.measure().capacity_hz;
        // on the timestamp clock a frame over a step late holds every frame after it late for good on a grid at the
        // display's rate: the one due after it goes instead
        let lateness =
            if self.stamped() { self.opts.lateness_intervals.min(1.0) } else { self.opts.lateness_intervals };
        let selection = self.queue.select_due(now, target_hz, capacity_hz, lateness);
        let backlog_skip = trigger == Trigger::Tick && self.backlog_skip(now, &selection);
        // the lock holds whole ticks: a polling host shows frames between them
        let mut due = if backlog_skip {
            Some(1)
        } else if trigger == Trigger::Tick && !self.polling() {
            self.tick_lock(now, selection.index)
        } else {
            selection.index
        };
        if due.is_some() && now - self.last_present_wall < self.present_gap_ms() {
            due = None;
            self.counters.held_by_host_limit += 1;
        }
        if due.is_some_and(|i| !backlog_skip && self.worth_waiting(now, i)) {
            due = None;
            self.waiting = true;
            self.counters.late_waits += 1;
        }

        let mut present = None;
        let mut dropped = 0;
        if let Some(index) = due {
            dropped = index as u32;
            if backlog_skip {
                self.counters.backlog_skips += 1;
            } else if self.opts.limit_to_display {
                self.counters.drops += index as u64;
                if index == 1 && self.at_display_rate() {
                    // one too many at the display's own rate is a fast source or a clock slip, not the GPU
                    self.control.stall(now);
                }
                match self.control.charge_drops(now, index, &self.control_opts) {
                    DropCharge::Charged => {}
                    DropCharge::StallExempt => self.counters.drops_stall_exempt += index as u64,
                    DropCharge::SettleExempt => self.counters.drops_settle_exempt += index as u64,
                }
            } else {
                self.counters.superseded += index as u64;
            }
            let entry = self.queue.present(index);
            let late = now - entry.due;
            if self.control.settled(now) {
                // learn fast, forget slowly; the decaying tail lets the delay pre-buffer delivery bursts
                self.late_avg = if late > self.late_avg {
                    self.late_avg * 0.7 + late * 0.3
                } else {
                    self.late_avg * 0.985 + late * 0.015
                };
                self.late_tail_ms = late.max(self.late_tail_ms * libm::exp((self.late_tail_t - now) / 700.0));
                self.late_tail_t = now;
            }
            let (frame, fallback) = match entry.frame {
                Some(f) => (f, false),
                None => {
                    self.counters.late_fallbacks += 1;
                    if let Some(r) = entry.request {
                        self.pending.remove(&r);
                    }
                    (entry.fallback, true)
                }
            };
            let mid = entry.mid && !fallback;
            self.last_present_wall = now;
            self.last_present_waited = std::mem::take(&mut self.waiting);
            self.counters.presents += 1;
            if mid {
                self.counters.presented_mids += 1;
            } else {
                self.counters.presented_sources += 1;
            }
            present = Some(Present { frame, due_ms: entry.due, late_ms: late, mid, fallback });
        }
        (present, dropped)
    }

    /// A mid is requested this long before its slot, so present blits interleave with computes.
    fn request_lead_ms(&self) -> f64 {
        let lead = self.pair_cost() / self.slices as f64 + 2.0 * (self.mid_cost() + self.present_cost.value()) + 8.0;
        if self.stamped() && self.display.ready() {
            // the delay leaves no slack for a slot asked for on the tick it is due: on a slow display (60 Hz) it is
            // asked for on the tick before
            lead.max(self.display.period_ms() + self.mid_cost() + self.present_cost.value())
        } else {
            lead
        }
    }

    fn drive_job(&mut self, now: f64) -> Vec<Request> {
        let lead = self.request_lead_ms();
        let mut out = Vec::new();
        if self.held_ticks.is_some() {
            return out;
        }
        let Some(job) = &mut self.job else { return out };
        while job.next < job.requests.len() && job.requests[job.next].due_ms - now <= lead {
            let r = job.requests[job.next];
            job.next += 1;
            out.push(r);
        }
        if job.next >= job.requests.len() {
            self.job = None;
        }
        for r in &out {
            self.issue(*r);
        }
        out
    }

    fn issue(&mut self, r: Request) {
        self.counters.requests += 1;
        if r.retime {
            self.pending.insert(r.id, Pending::Retime { source: r.previous });
            return;
        }
        let anchor = if r.t < 0.5 { r.previous } else { r.current };
        self.pending.insert(r.id, Pending::Mid);
        self.enqueue(Entry {
            due: r.due_ms,
            frame: None,
            fallback: Frame::Source(anchor),
            request: Some(r.id),
            mid: true,
            quiet_skip: false,
        });
    }

    fn flush_job(&mut self) -> Vec<Request> {
        let Some(job) = self.job.take() else { return Vec::new() };
        let rest: Vec<Request> = job.requests[job.next..].to_vec();
        for r in &rest {
            self.issue(*r);
        }
        rest
    }

    fn request(&mut self, previous: u32, current: u32, t: f64, due_ms: f64, retime: bool, probe: bool) -> Request {
        let id = self.next_request;
        self.next_request += 1;
        Request { id, previous, current, t: t as f32, due_ms, retime, probe }
    }

    fn rate_plan(&mut self, now: f64) -> OutputPlan {
        let source_hz = self.source.measured_hz();
        let (mid, pair, present) = (self.mid_cost(), self.pair_cost(), self.present_cost.value());
        let capped = self.opts.mode == RateMode::Auto && self.opts.fps_limit.is_some();
        let mode = match (self.opts.mode, self.opts.fps_limit) {
            (RateMode::Auto, None) if self.auto_exact => {
                let display_hz = self.display.measure().display_hz;
                RateMode::Target(self.auto_grid_hz().unwrap_or(display_hz))
            }
            (RateMode::Auto, Some(limit)) => {
                let limit = self.limit_on_grid(limit);
                let requested = match source_hz {
                    Some(hz) => {
                        let policy = self.auto_policy(hz, self.opts.motion_adaptive);
                        if policy.runnable {
                            limit.min(policy.presentation_hz)
                        } else {
                            limit.min(hz)
                        }
                    }
                    None => limit,
                };
                RateMode::Target(requested)
            }
            (m, _) => m,
        };
        let queue_capacity_hz =
            if self.opts.limit_to_display { f64::INFINITY } else { self.queue.capacity_hz(self.delay_ms) };
        let inputs = RateInputs {
            mode,
            strict_ceiling: capped,
            display: self.display.measure(),
            display_ready: self.display.ready(),
            source_hz,
            mid_cost_ms: mid,
            pair_cost_ms: pair,
            present_cost_ms: present,
            fill_display: self.opts.fill_display,
            limit_to_display: self.opts.limit_to_display,
            queue_capacity_hz,
            headroom: self.opts.display_headroom,
            compute_budget: self.opts.compute_budget,
            max_mids: self.queue.capacity() - 1,
            min_ratio: if self.auto_exact { AUTO_GRID_MIN_RATIO } else { 2.0 },
        };
        let mut plan = resolve_output_rate(&inputs);
        // a GPU that looks too slow for 2x is measured by one real pair with tiny assumed costs every 2.5 s
        let probe_timeout = source_hz.map_or(1500.0, |hz| (2.0 * 1000.0 / hz + 250.0).max(1500.0));
        if let Some(started) = self.gpu_probe_started {
            if !self.opts.gpu_timestamps || now - started > probe_timeout {
                self.gpu_probe_started = None;
            }
        }
        if self.gpu_probe_started.is_none()
            && self.opts.gpu_timestamps
            && plan.state == RateState::NoTwoXGpu
            && now - self.gpu_probe_last >= 2500.0
        {
            self.gpu_probe_started = Some(now);
            self.gpu_probe_last = now;
            self.counters.probes += 1;
        }
        if self.gpu_probe_started.is_some() {
            let minimum = plan.minimum_hz.unwrap_or(0.0);
            let mut probe = resolve_output_rate(&RateInputs {
                mode: RateMode::Target(minimum),
                strict_ceiling: false,
                mid_cost_ms: 0.1,
                pair_cost_ms: 0.1,
                ..inputs
            });
            probe.requested_hz = plan.requested_hz;
            probe.state = RateState::ProbingGpu;
            probe.clamp = Some(ClampReason::GpuProbe);
            probe.warning = Some("Checking GPU capacity at 2x".into());
            probe.probe = true;
            plan = probe;
        }
        let (plan, transitioned) = self.rate.sync(plan);
        if transitioned {
            // queued frames drain on the old grid; the just-arrived frame gets an arrival-time slot
            self.counters.rate_plan_resets += 1;
            self.bridge = true;
            self.reset_grid();
            self.job = None;
        }
        self.last_plan = Some(plan.clone());
        plan
    }

    fn at_display_rate(&self) -> bool {
        let display_hz = self.display.measure().display_hz;
        self.source
            .source_hz()
            .is_some_and(|hz| (self.factor as f64 * hz - display_hz).abs() <= display_hz * rate::CADENCE_TOLERANCE)
    }

    fn exact(&self) -> bool {
        self.opts.exact_cadence() || self.auto_exact
    }

    /// The grid of `UnevenSource::Even`: the clock on the frames' timestamps, the delay on the pairs' waits.
    fn stamped(&self) -> bool {
        self.opts.low_latency && self.opts.uneven_source == UnevenSource::Even && self.exact()
    }

    /// Snaps to the measured tick period, since a tiny rate error slips a tick every few seconds; a multiple of the
    /// source stays.
    fn on_ticks(&self, output_hz: f64) -> f64 {
        let tick_hz = 1000.0 / self.display.period_ms();
        let k = (tick_hz / output_hz).round();
        let of_source = self
            .source
            .measured_hz()
            .is_some_and(|s| ((output_hz / s).round() * s - output_hz).abs() <= 0.005 * output_hz);
        if !self.display.ready() || of_source || k < 1.0 || (tick_hz / k - output_hz).abs() > 0.015 * output_hz {
            output_hz
        } else {
            tick_hz / k
        }
    }

    /// 100 fps on 180 Hz alternates 1- and 2-tick holds.
    fn limit_on_grid(&self, limit: f64) -> f64 {
        let d = self.display.measure();
        let Some(source_hz) = self.source.measured_hz() else { return limit };
        if !self.opts.limit_to_display || !self.display.ready() || !d.measured || d.host_capped() {
            return limit;
        }
        let least = (limit * LIMIT_GRID_MIN_SHARE).max(AUTO_GRID_MIN_RATIO * source_hz);
        let tol = rate::CADENCE_TOLERANCE;
        match (1..=8).map(|k| d.display_hz / k as f64).find(|r| *r <= limit * (1.0 + tol)) {
            Some(grid) if grid >= least && grid < limit * (1.0 - tol) => grid,
            _ => limit,
        }
    }

    /// Auto's exact grid rate, or None where factors land evenly or the host cannot present on every tick.
    fn auto_grid_hz(&self) -> Option<f64> {
        let source_hz = self.source.measured_hz()?;
        let d = self.display.measure();
        if !d.measured || d.host_capped() {
            return None;
        }
        if self.source.regular() && rate::display_multiple(source_hz, d.display_hz).is_some() {
            return None;
        }
        let interval = 1000.0 / source_hz;
        let share = rate::AUTO_GPU_SHARE * self.budget_scale();
        let by_gpu = 1.0 + ((share * interval - self.pair_cost()) / self.mid_cost().max(0.01)).max(0.0);
        // with low_latency the grid is an uneven source's, whose in-betweens even its pace on fast motion most of
        // all: a rate that followed the motion would restart the output at every change
        let by_motion = if !self.opts.motion_adaptive || self.opts.low_latency {
            f64::INFINITY
        } else if self.motion_ceiling > rate::MOTION_LEVELS[2] {
            2.5
        } else if self.motion_ceiling > rate::MOTION_LEVELS[1] {
            3.75
        } else if self.motion_ceiling > rate::MOTION_LEVELS[0] {
            5.0
        } else {
            f64::INFINITY
        };
        let limit = by_gpu.min(by_motion).min(self.opts.max_factor as f64 + 1.0);
        let least = AUTO_GRID_MIN_RATIO * source_hz;
        let rates: Vec<f64> = (1..=8).map(|k| d.display_hz / k as f64).filter(|r| *r >= least).collect();
        let first = rates.iter().position(|r| r / source_hz <= limit).unwrap_or(rates.len().checked_sub(1)?);
        rates.get((first + self.control.penalty() as usize).min(rates.len() - 1)).copied()
    }

    fn vote_auto_grid(&mut self) {
        let eligible = self.opts.mode == RateMode::Auto && self.opts.fps_limit.is_none() && self.opts.limit_to_display;
        let grid_hz = if eligible && self.display.ready() { self.auto_grid_hz() } else { None };
        // low_latency: the grid only for an uneven source the host wants even, where Auto's factors generate (frames
        // as fast as the ticks get nothing from it but its delay); a rate read off a few frames does not end it
        let even = self.opts.uneven_source == UnevenSource::Even;
        let source_hz = self.source.measured_hz().unwrap_or(f64::INFINITY);
        let generating = grid_hz.is_some_and(|hz| self.auto_exact || (hz >= 2.0 * source_hz && self.factor >= 2));
        let want = match grid_hz {
            Some(_) if !self.opts.low_latency => true,
            Some(_) => even && generating && self.source.uneven(self.display.period_ms()),
            None => false,
        };
        if want == self.auto_exact {
            self.auto_exact_votes = 0;
            return;
        }
        self.auto_exact_votes += 1;
        let leaving_on_even_frames = self.auto_exact && self.opts.low_latency && even && generating;
        let votes = if leaving_on_even_frames { UNEVEN_GRID_LEAVE_VOTES } else { AUTO_GRID_VOTES };
        if self.auto_exact_votes >= votes {
            self.auto_exact = want;
            self.auto_exact_votes = 0;
            self.reset_output_cadence(false);
        }
    }

    /// The factor the mode settles at regardless of motion: what the delay floor is sized for.
    fn steady_factor(&self) -> u32 {
        match self.opts.mode {
            RateMode::Auto if !self.exact() => self.auto_policy(self.source.auto_source_hz(), false).factor,
            RateMode::Factor(f) => f,
            // the grid's frames per source frame, whole: the slots of one interval come and go with its length
            _ => match (self.rate.snapshot().and_then(|p| p.output_hz), self.source.measured_hz()) {
                (Some(out), Some(source)) if out > 0.0 && source > 0.0 => (out / source).floor().max(1.0) as u32,
                _ => self.factor,
            },
        }
    }

    /// Auto's factor for this interval and whether it runs (see `AUTO_HOLD_MS`).
    fn auto_settled_factor(&mut self, now: f64, source_hz: f64) -> (u32, bool) {
        let mut policy = self.auto_policy(source_hz, self.opts.motion_adaptive);
        let current = self.factor;
        let held = self.half_rate_policy(now, source_hz, current, policy.factor);
        if let Some(held) = held {
            policy = held;
        }
        if self.auto_changed_at == f64::NEG_INFINITY {
            // the start counts as a change: the queue fills and the estimates settle before the first rise
            self.auto_changed_at = now;
        }
        if policy.factor == current {
            self.auto_candidate = None;
            return (current, policy.runnable);
        }
        let free = held.unwrap_or_else(|| self.auto_policy(source_hz, false));
        let up = policy.factor > current;
        let since = match self.auto_candidate {
            Some((dir, since)) if dir == up => since,
            _ => {
                self.auto_candidate = Some((up, now));
                now
            }
        };
        if current > free.factor || (now - since >= AUTO_ASK_MS && now - self.auto_changed_at >= AUTO_HOLD_MS) {
            self.auto_candidate = None;
            self.auto_changed_at = now;
            return (policy.factor, policy.runnable);
        }
        // the factor in use fits wherever the motion-free factor does
        (current, free.runnable)
    }

    /// Auto's factor near half the display's rate (`half_rate`), in place of `capped`, the display's cap: `Smooth`
    /// keeps x2 to `HALF_RATE_TICKS` while the in-betweens the ticks have room for fit the GPU, `Fast` keeps x1 to
    /// `HALF_RATE_FAST_TICKS`; neither takes its factor in the band, so a source steady there stays where Auto put it.
    fn half_rate_policy(&mut self, now: f64, source_hz: f64, current: u32, capped: u32) -> Option<rate::AutoPolicy> {
        let wall = self.source.wall_ms();
        let ticks = wall / self.display.period_ms();
        let fast = self.opts.half_rate == HalfRate::Fast;
        let bound = if fast { HALF_RATE_FAST_TICKS } else { HALF_RATE_TICKS };
        // Smooth leaves x2 once the rate is over the bound, Fast leaves x1 once it is under
        let past = ticks.is_nan() || if fast { ticks >= bound } else { ticks < bound };
        self.half_rate_past = if past { self.half_rate_past.or(Some(now)) } else { None };
        let left = self.half_rate_past.is_some_and(|since| now - since >= HALF_RATE_LEAVE_MS);
        // without low_latency an uneven source near half the display's rate goes on Auto's exact grid, which fills
        // the ticks itself
        let band = self.opts.limit_to_display
            && self.opts.low_latency
            && self.opts.max_factor >= 2
            && self.display.ready()
            && ticks <= HALF_RATE_TICKS_ABOVE
            && !left;
        self.half_rate = false;
        if fast {
            let one = self.auto_policy_within(source_hz, false, 1, false);
            return (band && current <= 1 && capped >= 2).then_some(one);
        }
        // a pair is made only for an interval that gets an in-between: one in (ticks - 1) over half the rate. Kept
        // while the GPU keeps up: Auto's own margin is for taking a factor, and at its edge the costs wobble across it
        let work = (ticks - 1.0).clamp(0.0, 1.0) * (self.pair_cost() + self.mid_cost());
        let fits = work <= self.budget_scale() * wall && self.control.penalty() == 0;
        self.half_rate = band && current >= 2 && capped < 2 && fits;
        let two = self.auto_policy_within(source_hz, false, 2, false);
        self.half_rate.then_some(rate::AutoPolicy { factor: 2, runnable: true, ..two })
    }

    /// `compute_budget` against its default: the GPU shares of Auto and of a fixed factor scale with it.
    fn budget_scale(&self) -> f64 {
        self.opts.compute_budget / DEFAULT_COMPUTE_BUDGET
    }

    fn auto_policy(&self, source_hz: f64, motion_adaptive: bool) -> rate::AutoPolicy {
        self.auto_policy_within(source_hz, motion_adaptive, self.opts.max_factor, self.opts.limit_to_display)
    }

    fn auto_policy_within(
        &self,
        source_hz: f64,
        motion_adaptive: bool,
        max_factor: u32,
        limit_to_display: bool,
    ) -> rate::AutoPolicy {
        let display = self.display.policy_measure();
        auto_factor_within(
            &AutoInputs {
                max_factor,
                mid_cost_ms: self.mid_cost(),
                pair_cost_ms: self.pair_cost(),
                source_hz,
                unique_interval_ms: self.source.unique_ms(),
                wall_interval_ms: self.source.wall_ms(),
                display_capacity_hz: display.capacity_hz,
                display_hz: display.display_hz,
                even_cadence: self.display.ready() && !self.opts.low_latency,
                cadence_hz: self.source.source_hz().unwrap_or(source_hz),
                limit_to_display,
                queue_capacity_hz: self.queue.capacity_hz(self.delay_ms),
                headroom: self.opts.display_headroom,
                motion_avg: self.motion_ceiling,
                motion_adaptive,
                penalty: self.control.penalty(),
            },
            rate::AUTO_GPU_SHARE * self.budget_scale(),
        )
    }

    fn history_break(&mut self) {
        self.counters.history_breaks += 1;
        self.job = None;
        self.prev = None;
        self.prev2 = None;
        self.reset_grid();
    }

    /// A source frame arrived, its interval kind known. Returns the requests that must be generated before the pair
    /// changes (leftovers of the previous pair).
    pub fn source_frame(&mut self, now: f64, frame: SourceFrame) -> Vec<Request> {
        self.seen = self.seen.max(now);
        self.log(TraceEvent::Source {
            t: now,
            id: frame.id,
            pts: frame.pts_ms,
            kind: frame.kind,
            motion: frame.motion,
            skipped: frame.skipped,
        });
        self.counters.sources += 1;
        let dt = self.source.wall_sample(now);
        let moved = frame.motion.is_some_and(|m| m >= REST_MOTION);
        let slow_moving = dt > REST_INTERVAL_MS && source::plausible_frame_step(dt) && moved;
        self.slow_moving = if slow_moving { self.slow_moving + 1 } else { 0 };
        let pts_ms = self.content_pts(frame.pts_ms, frame.skipped);
        let pts_step = self.last_pts.map(|p| (pts_ms - p) / self.source.playback_rate());
        let decoded = match self.last_pts {
            Some(p) => (pts_ms - p) / (frame.skipped + 1) as f64,
            None => dt,
        };
        self.last_pts = Some(pts_ms);
        if frame.skipped > 0 {
            // never interpolate across the missing frame; keep the clock if the timestamp step spans it
            self.history_break();
            if !pts_step.is_some_and(source::plausible_frame_step) {
                self.source.reset_clock();
            }
        }
        let rate_changed = self.source.push_decoded(decoded);
        if rate_changed {
            self.counters.rate_transitions += 1;
        }
        // queue, clock and delay carry on, or a source whose rate wanders loses its queued frames at every change. The
        // grid keeps its pair and requests and starts again on the delay, which its slots drift up to a step from.
        if rate_changed && !self.exact() {
            self.reset_output_cadence(false);
            self.prev = None;
            self.prev2 = None;
        } else if rate_changed && !self.stamped() {
            self.reset_grid();
        }
        if self.stamped() {
            self.delay_ms += self.source.advance_clock_stamped(now, pts_step);
        } else {
            let tick_ms = if self.display.ready() { self.display.floor_ms() } else { 0.0 };
            self.source.advance_clock(now, pts_step, tick_ms);
            if self.opts.low_latency && !self.exact() {
                self.source.clock_not_after(now);
            }
        }

        // the delay must cover the batch compute (own plus the previous draining), or high factors drop early mids
        let wall_pair = self.source.wall_pair_ms();
        self.vote_auto_grid();
        let exact = self.exact();
        if rate_changed && !exact {
            // k / n in-betweens planned for the old rate may exceed the display; on the exact grid they stay
            let stand_ins = &self.stand_ins;
            let gone = self.queue.discard(|e| e.mid && !e.frame.is_some_and(|f| stand_ins.contains(&f)));
            self.counters.discarded += gone as u64;
        }
        self.update_delay(exact, wall_pair);
        self.sync_queue_capacity();

        let sched_t = self.source.sched_t();
        let src_at = sched_t + self.delay_ms;
        if rate_changed {
            self.counters.discarded += self.queue.discard_after(src_at) as u64;
        }
        // the clock's step, not the arrival average; on the exact grid the timestamp step, for sources that skip frames
        let interval = if exact {
            pts_step.filter(|d| source::plausible_frame_step(*d)).unwrap_or(wall_pair)
        } else {
            self.source.sched_step_ms().unwrap_or(self.source.wall_ms())
        };
        let start_at = sched_t - interval + self.delay_ms;
        let prev_due = self.last_source_due.replace(src_at).unwrap_or(start_at);
        let plan = if exact { Some(self.rate_plan(now)) } else { None };
        let cadence_mode = plan.as_ref().is_some_and(|p| p.interpolation_allowed);
        if frame.kind == IntervalKind::Cut {
            self.queue.mark_last_source_quiet();
        }
        // the timestamp clock's grid takes over at its own slots; a frame at its arrival slot among them would hold
        // every slot after it a tick late on a grid at the display's rate
        if !cadence_mode || (self.bridge && !self.stamped()) {
            self.enqueue_source(frame.id, src_at, frame.kind == IntervalKind::Hold);
        }
        self.bridge = false;

        self.note_motion(now, frame.motion);
        match frame.kind {
            IntervalKind::Cut => {
                self.counters.cuts += 1;
                self.source.mark_unique_at(now);
            }
            IntervalKind::Hold => self.counters.holds += 1,
            IntervalKind::Motion => self.source.note_unique(now),
        }
        let cur = Prev {
            id: frame.id,
            interpolate: frame.kind == IntervalKind::Motion,
            held: frame.kind == IntervalKind::Hold,
            span_ms: interval,
        };
        let Some(prev) = self.prev else {
            if cadence_mode {
                self.enqueue_source(frame.id, src_at, false);
            }
            self.prev = Some(cur);
            return Vec::new();
        };
        let flush = self.flush_job();
        let clock_step = self.source.sched_step_ms().filter(|_| self.source.stamp_jumped());
        let iv = SourceInterval { prev, cur, sched_t, span_ms: interval, start_at, wall_pair, prev_due, clock_step };
        if exact {
            self.plan_exact_interval(now, plan.filter(|p| p.interpolation_allowed), &iv);
        } else {
            self.plan_factor_interval(now, &iv);
        }
        self.advance(prev, cur);
        self.slices = self.slices_before_due(now);
        self.held_ticks = (self.slices > 1 && self.job.is_some()).then_some(self.slices);
        flush
    }

    /// `wanted_slices`, fewer where the pair's first in-between is due before that many ticks (with the frame and
    /// present it waits for); whole below two.
    fn slices_before_due(&self, now: f64) -> u32 {
        let wanted = self.wanted_slices();
        let Some(first) = self.job.as_ref().and_then(|j| j.requests.first()) else { return wanted };
        let room = first.due_ms - now - self.mid_cost() - self.present_cost.value();
        let fit = (room / self.display.period_ms()).floor();
        if wanted < 2 || fit < 2.0 {
            1
        } else {
            wanted.min(fit as u32)
        }
    }

    /// What the display shows over the delay and the requests' lead, `queue_capacity` at the least: a count of its own
    /// fits one display (24 at a 60 ms delay are 400 frames a second, short of 480 Hz).
    fn sync_queue_capacity(&mut self) {
        let shown = if self.opts.limit_to_display && self.display.ready() {
            let ms = self.delay_ms + self.request_lead_ms();
            (self.display.measure().capacity_hz * ms / 1000.0).ceil() as usize + 2
        } else {
            0
        };
        self.queue.set_capacity(self.opts.queue_capacity.max(shown));
    }

    fn update_delay(&mut self, exact: bool, wall_pair: f64) {
        let stamped = self.stamped();
        let at_rest = self.source.wall_ms() > REST_INTERVAL_MS && self.slow_moving < SLOW_MOVING_FRAMES;
        if self.opts.low_latency && (!exact || stamped) && at_rest {
            return;
        }
        if stamped {
            // A pair's in-betweens start at its first frame's time and none can be made before its second frame is
            // in: the delay is that wait and the work, with no video window on top.
            let Some(wait) = self.source.pair_wait_ms(PAIR_WAIT_SHARE) else { return };
            let work = self.pair_span_ms(self.wanted_slices()) + self.mid_cost() + self.present_cost.value();
            let target = (wait + work).min(self.opts.delay_max_ms);
            let rise = if target - self.delay_ms > UNEVEN_DELAY_SHORT_MS { UNEVEN_DELAY_RISE_MS } else { 0.25 };
            self.delay_ms += (target - self.delay_ms).clamp(-0.25, rise);
            return;
        }
        let burst_pad = ((self.late_avg - 4.0) * 2.0).max((self.late_tail_ms - 8.0) * 2.0).clamp(0.0, 60.0);
        let lookahead = if self.opts.lookahead { wall_pair.min(120.0) } else { 0.0 };
        let measured_mid = self.mid_cost.value();
        let wanted = self.wanted_slices();
        let pair = self.pair_span_ms(wanted);
        // on what holds still, not the factor of the moment: a moving floor moves the picture's timeline
        let fast = measured_mid > 0.0 && measured_mid < 6.0 && self.steady_factor() <= 3;
        let floor = if fast { self.opts.delay_floor_ms * 0.7 } else { self.opts.delay_floor_ms } + lookahead;
        let max = if exact { EXACT_DELAY_MAX_MS } else { self.opts.delay_max_ms } + lookahead;
        // the factors' first in-between is due 1/N of an interval after its pair's first frame and needs the second:
        // past the video window when the source is slow (under about 16 fps)
        let n = self.steady_factor().max(self.factor).max(1) as f64;
        let first = if exact || self.opts.low_latency {
            0.0
        } else {
            ((1.0 - 1.0 / n) * wall_pair + pair + self.mid_cost() + self.present_cost.value()).min(max)
        };
        let target = if self.opts.low_latency && !exact {
            // The first in-between is due 1/N of an interval after its source frame and needs the next one.
            // At factor 1 nothing is generated, so no generation term. No burst pad: at the display's rate
            // the lateness it would pad is the queue's own backlog, and a longer delay does not shorten it.
            let n = self.steady_factor().max(self.factor);
            let wall = self.source.wall_ms();
            let spread = self.spread_for(n, wall);
            // over half the display's rate the in-between is due just before the tick after its first frame's
            let wait = if self.half_rate { wall - 0.9 * self.display.period_ms() } else { 0.0 };
            let work =
                if n >= 2 { (spread * (1.0 - 1.0 / n as f64) * wall).max(wait) + pair + self.mid_cost() } else { 0.0 };
            // a late in-between is waited for until a tick before the next entry (`worth_waiting`), and a late
            // source frame goes out on the next tick: the arrival jitter needs a reserve only beyond that window
            let window = if self.display.ready() {
                (spread * wall / n.max(1) as f64 - self.least_spacing_ms()).max(0.0)
            } else {
                0.0
            };
            let jitter = if spread < 1.0 { 0.0 } else { (self.source.arrival_late_ms() - window).max(0.0) };
            (work + self.present_cost.value() + jitter).min(max)
        } else {
            // a sliced pair is done that long after its frame, and the factors' first in-between is due (1 - 1/N) of
            // an interval before the frame
            let pair = if wanted > 1 && !exact { pair + (1.0 - 1.0 / n) * wall_pair } else { pair };
            presentation_delay_ms(
                exact,
                wall_pair,
                self.mid_cost() + self.present_cost.value(),
                pair,
                burst_pad,
                floor,
                max,
            )
            .max(first)
        };
        // each ms the delay moves shifts the picture's timeline: 2 ms per frame is a visible hitch, 0.25 is not
        let (rise, fall) = if exact {
            (wall_pair.max(2.0), 2.0)
        } else if self.opts.low_latency {
            // a faster rise chases the uneven start of a motion and holds its first frames back; under 10 fps the
            // delay moves as far a second as at 60 fps, or a slow game waits a minute for it
            let step = if self.source.wall_ms() > REST_INTERVAL_MS { 0.015 * self.source.wall_ms() } else { 0.25 };
            (step, step)
        } else {
            let rise = if burst_pad > 0.0 {
                2.0
            } else if first - self.delay_ms > UNEVEN_DELAY_SHORT_MS {
                UNEVEN_DELAY_RISE_MS
            } else {
                0.25
            };
            (rise, 0.25)
        };
        self.delay_ms += (target - self.delay_ms).clamp(-fall, rise);
    }

    fn note_motion(&mut self, now: f64, motion: Option<f64>) {
        if let Some(m) = motion {
            if m < 90.0 {
                self.motion_avg = self.motion_avg * 0.7 + m * 0.3;
            }
        }
        if let Some(m) = motion.filter(|m| *m < 90.0) {
            if self.motion_ceiling_at == f64::NEG_INFINITY {
                self.motion_ceiling = m;
            } else {
                let k = 1.0 - (-(now - self.motion_ceiling_at).max(0.0) / MOTION_CEILING_MS).exp();
                self.motion_ceiling += (m - self.motion_ceiling) * k;
            }
            self.motion_ceiling_at = now;
        }
    }

    /// By the pair's own span (the clock step when its second frame came), not the current step. Back from the current
    /// frame by the step the clock took: a timestamp that jumped ahead of its frame (a clip that loops) moved the clock
    /// by the arrival's step only, and the pair's own slots would land that jump early.
    fn lookahead_start(&self, iv: &SourceInterval) -> f64 {
        iv.sched_t - iv.clock_step.unwrap_or(iv.span_ms) - iv.prev.span_ms + self.delay_ms
    }

    fn plan_exact_interval(&mut self, now: f64, plan: Option<OutputPlan>, iv: &SourceInterval) {
        let Some(plan) = plan else {
            self.factor = 1;
            return;
        };
        let (prev, cur) = (iv.prev, iv.cur);
        let (mid, pair, present) = (self.mid_cost(), self.pair_cost(), self.present_cost.value());
        let output_hz = self.on_ticks(plan.output_hz.unwrap_or(0.0));
        // video mode: the Stream generates one interval back, (prev2, prev), so the grid plans that one
        let (first, second, start, span, wanted) = if self.opts.lookahead {
            let Some(p2) = self.prev2 else { return };
            (p2.id, prev.id, self.lookahead_start(iv), prev.span_ms, interpolates_back(p2, prev, cur))
        } else {
            (prev.id, cur.id, iv.start_at, iv.span_ms, cur.interpolate)
        };
        let interpolate = wanted && target_needs_interpolation(1000.0 / iv.wall_pair, output_hz);
        if self.stamped() && self.grid_next_at > 0.0 {
            // each slot shows the moment the delay before it, on the grid's ticks: a grid left behind a rising delay
            // would show a pair's first slots before its second frame can be in
            let step = 1000.0 / output_hz;
            if self.grid_next_at < start {
                self.grid_next_at += ((start - self.grid_next_at) / step).ceil() * step;
            }
            self.grid_phase_ms = self.grid_next_at - start;
        } else if interpolate {
            self.keep_on_frames(output_hz, start, span, iv.wall_pair);
        }
        let mut grid = plan_source_cadence(self.grid_next_at, self.grid_phase_ms, start, span, output_hz, interpolate);
        self.grid_next_at = grid.next_at;
        self.grid_phase_ms = grid.next_phase_ms;
        if self.stamped() {
            // slots a late second frame left in the past are given up: shown late, each would hold every slot after
            // it a tick late for good on a grid at the display's rate
            let ready = now + self.pair_span_ms(self.wanted_slices()) + self.mid_cost() + self.present_cost.value();
            grid.slots.retain(|s| s.at >= if s.kind == Kind::Interpolate { ready } else { now });
        }
        self.schedule_anchors(&grid.slots, first, second);
        self.factor = grid.slots.len().max(1) as u32;
        let end_anchor = self.grid_end_anchor.take().filter(|(id, _)| *id == first);
        if grid.overflowed {
            self.enqueue_source(second, start + span, false);
            return;
        }
        if self.opts.lookahead {
            self.grid_end_anchor = grid.slots.last().filter(|s| s.kind == Kind::Current).map(|s| (second, s.at));
        }
        let mids: Vec<Slot> = grid.slots.iter().copied().filter(|s| s.kind == Kind::Interpolate).collect();
        if !interpolate || mids.is_empty() {
            return;
        }
        let budget = iv.wall_pair * self.opts.compute_budget;
        let fits = pair_gpu_cost(mids.len() as u32, grid.slots.len() as f64, mid, present, pair) <= budget;
        // a lower plan helps where it still has an in-between an interval. Not with every tick an in-between: the grid
        // is off the frames (`keep_on_frames`), not past its plan; not with `low_latency`: a game's rate wanders, and
        // the held plan rides out those swings
        let lower_helps = pair_gpu_cost(1, 2.0, mid, present, pair) <= budget;
        self.rate.note_fit(fits || mids.len() == grid.slots.len() || !lower_helps || self.opts.low_latency);
        if !fits {
            self.counters.pairs_skipped_gpu += 1;
            let mut anchors = mids.clone();
            plan::fallback_to_anchors(&mut anchors);
            self.schedule_anchors(&anchors, first, second);
            return;
        }
        let mut requests = Vec::new();
        if self.opts.lookahead {
            let real = end_anchor
                .map(|(_, at)| at)
                .or_else(|| grid.slots.iter().find(|s| s.kind == Kind::Previous).map(|s| s.at));
            if let Some(at) = real {
                requests.push(self.request(first, second, 0.0, at, true, plan.probe));
            }
        }
        for s in &mids {
            requests.push(self.request(first, second, s.t, s.at, false, plan.probe));
        }
        self.job = Some(Job { requests, next: 0 });
    }

    /// A grid of whole steps per source interval whose slots slipped off the source frames (an uneven step of the
    /// source's clock) has an in-between in every slot, one more than its plan counts on; when that one does not fit
    /// the interval, the phase goes back onto the frames, the picture by half a step at most, instead of every
    /// in-between of the interval being given up. Not where that would take the grid more than a step from its clock:
    /// it would skip a slot to catch up.
    fn keep_on_frames(&mut self, output_hz: f64, start: f64, span: f64, wall_pair: f64) {
        let step = 1000.0 / output_hz;
        let n = (span / step).round();
        let phase = self.grid_phase_ms.rem_euclid(step);
        let whole = n >= 2.0 && (span - n * step).abs() <= ON_FRAME_STEPS * step;
        if self.grid_next_at <= 0.0 || !whole || phase.min(step - phase) <= ON_FRAME_STEPS * step {
            return;
        }
        let on_frames = (self.grid_phase_ms / step).round() * step;
        if (start + on_frames - self.grid_next_at).abs() > step {
            return;
        }
        let (mid, pair, present) = (self.mid_cost(), self.pair_cost(), self.present_cost.value());
        let budget = wall_pair * self.opts.compute_budget;
        let k = n as u32;
        if pair_gpu_cost(k, n, mid, present, pair) > budget && pair_gpu_cost(k - 1, n, mid, present, pair) <= budget {
            self.grid_phase_ms = on_frames;
        }
    }

    fn fixed_held_factor(&mut self, requested: u32, source_hz: f64, interval_ms: f64) -> u32 {
        let costs = FixedCosts {
            mid_ms: self.mid_cost(),
            present_ms: self.present_cost.value(),
            pair_ms: self.pair_cost(),
            source_hz,
            unique_interval_ms: self.source.unique_ms(),
            source_interval_ms: interval_ms,
        };
        let fits = |share| fixed_factor_within(requested, share, costs);
        let cap = fits(0.9 * self.budget_scale());
        let n = match self.fixed_n.map(|n| n.min(requested)) {
            Some(held) if cap >= held => held.max(fits(FIXED_RISE_SHARE * self.budget_scale())),
            _ => cap,
        };
        self.fixed_n = Some(n);
        n
    }

    fn plan_factor_interval(&mut self, now: f64, iv: &SourceInterval) {
        let (prev, cur) = (iv.prev, iv.cur);
        let (mid, pair, present) = (self.mid_cost(), self.pair_cost(), self.present_cost.value());
        let source_hz = self.source.auto_source_hz();
        let (n, run, probe) = match self.opts.mode {
            RateMode::Auto => {
                let (mut n, runnable) = self.auto_settled_factor(now, source_hz);
                let mut run = runnable || (n > 1 && self.control.gpu_keeping_up(&self.control_opts));
                let mut probe = false;
                if run {
                    self.control.probe_reset(now, &self.control_opts);
                } else if n > 1 && self.control.probe_due(now, &self.control_opts) {
                    n = 2;
                    run = true;
                    probe = true;
                    self.counters.probes += 1;
                    self.control.probe_fire(now, &self.control_opts);
                }
                (n, run, probe)
            }
            RateMode::Factor(f) => {
                // no more in flight than the queue holds, or each new one evicts the frame about to be shown
                let by_queue = (self.queue.capacity_hz(self.delay_ms) / source_hz.max(1.0)).floor().max(1.0) as u32;
                let n = self.fixed_held_factor(f, source_hz, self.source.wall_ms()).min(by_queue);
                let costs = FixedCosts {
                    mid_ms: mid,
                    present_ms: present,
                    pair_ms: pair,
                    source_hz,
                    unique_interval_ms: self.source.unique_ms(),
                    source_interval_ms: iv.wall_pair,
                };
                let run = fixed_factor_runs(n, costs);
                (n, run, false)
            }
            RateMode::DisplayHz | RateMode::Target(_) => unreachable!("exact modes planned above"),
        };
        self.factor = n;
        if run && n > 1 {
            if self.opts.lookahead {
                // the interval before, (prev2, prev); its t 0 slot may be re-timed and replace the queued source
                if let Some(p2) = self.prev2 {
                    if interpolates_back(p2, prev, cur) {
                        let at = self.lookahead_start(iv);
                        let mut requests = vec![self.request(p2.id, prev.id, 0.0, at, true, probe)];
                        for k in 1..n {
                            let t = k as f64 / n as f64;
                            requests.push(self.request(p2.id, prev.id, t, at + t * prev.span_ms, false, probe));
                        }
                        self.job = Some(Job { requests, next: 0 });
                    }
                }
            } else if cur.interpolate && self.half_rate {
                // over half the display's rate the in-between goes on the tick between the two frames' ticks, at that
                // tick's moment; where they have none between them it would only push one of them off the screen
                if let Some((t, due)) = self.tick_between(iv.prev_due, iv.start_at + iv.span_ms) {
                    let request = self.request(prev.id, cur.id, t, due, false, probe);
                    self.job = Some(Job { requests: vec![request], next: 0 });
                }
            } else if cur.interpolate {
                // a long interval after a skipped frame has room the steady rate does not: compressing its in-betweens
                // crowds the short ones after it
                let spread = self.spread_for(n, iv.span_ms).max(self.spread_for(n, self.source.wall_ms()));
                let requests = (1..n)
                    .map(|k| {
                        let even = k as f64 / n as f64;
                        let t = if spread < 1.0 { 1.0 - spread * (1.0 - even) } else { even };
                        self.request(prev.id, cur.id, t, iv.start_at + t * iv.span_ms, false, probe)
                    })
                    .collect();
                self.job = Some(Job { requests, next: 0 });
            }
        }
    }

    /// The display's tick after the one that shows a frame due at `a`, when it comes before the one that shows the
    /// frame due at `b`: the phase that spaces the picture evenly over the ticks between them, and a due time that
    /// falls to it.
    fn tick_between(&self, a: f64, b: f64) -> Option<(f64, f64)> {
        let (last, period) = (self.last_tick?, self.display.period_ms());
        let first = ((a - last) / period).ceil();
        let ticks = ((b - last) / period).ceil() - first;
        if ticks < 2.0 {
            return None;
        }
        // due just before its tick: the latest it can be generated
        Some((1.0 / ticks, last + (first + 0.9) * period))
    }

    /// `Timestamps::Arrival`: a frame's content time, the arrival of the frame before while the frame times wander (a
    /// game without a limiter starts each frame as the one before is shown), its own while they are even. A tenth a
    /// frame between the two, so the picture's timeline does not jump.
    fn content_pts(&mut self, pts: f64, skipped: u32) -> f64 {
        let before = self.last_given_pts.replace(pts);
        if self.opts.timestamps == Timestamps::Content {
            return pts;
        }
        let wander = self.display.ready() && self.source.uneven(self.display.period_ms());
        self.arrival_share = (self.arrival_share + if wander { 0.1 } else { -0.1 }).clamp(0.0, 1.0);
        match before {
            Some(b) if skipped == 0 && source::plausible_frame_step(pts - b) => pts - self.arrival_share * (pts - b),
            _ => pts,
        }
    }

    fn advance(&mut self, prev: Prev, cur: Prev) {
        self.prev2 = Some(prev);
        self.prev = Some(cur);
    }

    fn schedule_anchors(&mut self, slots: &[Slot], previous: u32, current: u32) {
        for s in slots {
            match s.kind {
                Kind::Previous => self.enqueue_source(previous, s.at, false),
                Kind::Current => self.enqueue_source(current, s.at, false),
                Kind::Interpolate => {}
            }
        }
    }
}
