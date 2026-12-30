//! The source as seen through its timestamps: the decoded cadence, the unique-frame rate and the smoothed clock
//! that places presentations.
use super::display::nearest_rate;

/// Decoded cadences a measured rate snaps to.
pub const COMMON_VIDEO_RATES: [f64; 16] = [
    24000.0 / 1001.0,
    24.0,
    25.0,
    30000.0 / 1001.0,
    30.0,
    48000.0 / 1001.0,
    48.0,
    50.0,
    60000.0 / 1001.0,
    60.0,
    72.0,
    75.0,
    90.0,
    100.0,
    120000.0 / 1001.0,
    120.0,
];
pub const VIDEO_RATE_NORMALIZE_TOLERANCE: f64 = 0.015;
const VIDEO_RATE_HOLD_TOLERANCE: f64 = 0.03;
pub const VIDEO_RATE_MATCH_TOLERANCE: f64 = 0.005;
const WINDOW: usize = 32;
const TRANSITION_TOLERANCE: f64 = 0.12;
const TRANSITION_SAMPLES: u32 = 4;
/// The span of the window a rate change is judged on: a capture's steps on the display's ticks swing a quarter
/// around the rate, and four to a side by chance looked like a change; over this span they cancel.
const TRANSITION_SPAN_MS: f64 = 250.0;
const FAST_SIGNAL_WINDOW: usize = 4;
/// With `low_latency` a source slower than 10 fps on which next to nothing moves is at rest (a blinking cursor, a
/// clock), not a rate to wait for.
pub(crate) const REST_INTERVAL_MS: f64 = 100.0;
/// How far the clock on the timestamps may stand from the arrivals before it starts again from one.
const STAMPED_BEHIND_MS: f64 = 250.0;
const STAMPED_AHEAD_MS: f64 = 50.0;
/// How far a frame may come from its timestamp's place on the schedule clock for the clock to follow the timestamp.
const CLOCK_FOLLOW_MS: f64 = 80.0;
/// Pairs the waits of an uneven source are judged on: about three seconds of a game.
const PAIR_WAIT_WINDOW: usize = 128;

/// A step between two frames that can be a frame interval: not two frames handed over at once, not below 2 fps.
pub(crate) fn plausible_frame_step(ms: f64) -> bool {
    ms > 0.5 && ms < 500.0
}

fn plausible_decoded_interval(ms: f64) -> bool {
    ms > 0.5 && ms < 2000.0
}

pub fn normalize_video_rate(hz: f64, tolerance: f64) -> f64 {
    let nearest = nearest_rate(&COMMON_VIDEO_RATES, hz);
    if ((hz - nearest) / nearest).abs() <= tolerance {
        nearest
    } else {
        hz
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CadenceEstimate {
    pub interval_ms: f64,
    pub source_hz: f64,
    pub raw_hz: f64,
    pub sample_count: usize,
}

/// Media timestamps jitter in quantised short / long pairs: a median follows whichever side holds the middle slot,
/// a symmetric trimmed mean cancels the pairs and rejects isolated doubled frames or stalls. Once a common decoded
/// cadence is established it is held through 3 % noise; a sustained real change still moves the window outside
/// that band and acquires the new cadence.
pub fn estimate_source_cadence(samples: &[f64], fallback_interval_ms: f64) -> CadenceEstimate {
    let mut valid: Vec<f64> = samples.iter().copied().filter(|v| plausible_decoded_interval(*v)).collect();
    valid.sort_by(f64::total_cmp);
    if valid.is_empty() {
        let hz = normalize_video_rate(1000.0 / fallback_interval_ms, VIDEO_RATE_NORMALIZE_TOLERANCE);
        return CadenceEstimate {
            interval_ms: 1000.0 / hz,
            source_hz: hz,
            raw_hz: 1000.0 / fallback_interval_ms,
            sample_count: 0,
        };
    }
    let trim = if valid.len() >= 8 { (valid.len() / 10).max(1) } else { 0 };
    let robust = if trim > 0 && trim * 2 < valid.len() { &valid[trim..valid.len() - trim] } else { &valid[..] };
    let robust_ms = robust.iter().sum::<f64>() / robust.len() as f64;
    let raw_hz = 1000.0 / robust_ms;
    let measured_hz = normalize_video_rate(raw_hz, VIDEO_RATE_NORMALIZE_TOLERANCE);
    let previous_hz = 1000.0 / fallback_interval_ms;
    let previous_nominal = nearest_rate(&COMMON_VIDEO_RATES, previous_hz);
    let previous_is_nominal = ((previous_hz - previous_nominal) / previous_nominal).abs() < 1e-9;
    let hold = valid.len() >= 8
        && previous_is_nominal
        && ((raw_hz - previous_nominal) / previous_nominal).abs() <= VIDEO_RATE_HOLD_TOLERANCE;
    let source_hz = if hold { previous_nominal } else { measured_hz };
    CadenceEstimate { interval_ms: 1000.0 / source_hz, source_hz, raw_hz, sample_count: valid.len() }
}

/// The mean without the extremes: a sixth from each end once there are five or more.
fn trimmed_mean(values: impl Iterator<Item = f64>) -> f64 {
    let mut v: Vec<f64> = values.collect();
    v.sort_by(f64::total_cmp);
    let trim = if v.len() >= 5 { (v.len() / 6).max(1) } else { 0 };
    let kept = &v[trim..v.len() - trim];
    kept.iter().sum::<f64>() / kept.len() as f64
}

/// A target at or below the decoded rate is a decimation job, not frame generation.
pub fn target_needs_interpolation(source_hz: f64, target_hz: f64) -> bool {
    let s = normalize_video_rate(source_hz, VIDEO_RATE_NORMALIZE_TOLERANCE);
    let t = normalize_video_rate(target_hz, VIDEO_RATE_NORMALIZE_TOLERANCE);
    t > s && (t - s) / s > VIDEO_RATE_MATCH_TOLERANCE
}

/// The source rate the Auto policy budgets against. Before the decoded cadence is established the first real sample
/// replaces the 24 fps start-up fallback; afterwards two recent fast samples are required, so one timestamp outlier
/// cannot suppress Auto for the whole 32-sample window.
pub fn estimate_auto_source_hz(
    decoded_interval_ms: f64,
    decoded_samples: &[f64],
    wall_interval_ms: f64,
    playback_rate: f64,
) -> f64 {
    let valid: Vec<f64> = decoded_samples.iter().copied().filter(|v| plausible_decoded_interval(*v)).collect();
    let mut recent: Vec<f64> = valid[valid.len().saturating_sub(FAST_SIGNAL_WINDOW)..].to_vec();
    recent.sort_by(f64::total_cmp);
    let recent_fast = if valid.len() < 8 {
        recent.first().copied()
    } else if recent.len() >= 2 {
        Some(recent[1])
    } else {
        None
    };
    let wall_media =
        if valid.len() < 2 && wall_interval_ms.is_finite() { Some(wall_interval_ms * playback_rate) } else { None };
    let fastest = [Some(decoded_interval_ms), recent_fast, wall_media]
        .into_iter()
        .flatten()
        .filter(|v| plausible_decoded_interval(*v))
        .fold(f64::INFINITY, f64::min);
    if fastest.is_finite() {
        playback_rate * 1000.0 / fastest
    } else {
        24.0 * playback_rate
    }
}

/// Presentations per second when `factor - 1` mids are made for every unique frame and every source frame is shown.
pub fn mixed_presentation_hz(source_hz: f64, unique_hz: f64, factor: u32) -> f64 {
    source_hz + (factor.max(1) - 1) as f64 * unique_hz.min(source_hz)
}

pub fn cap_factor_for_display(max_factor: u32, source_hz: f64, unique_hz: f64, display_hz: f64) -> u32 {
    let mut factor = max_factor.max(1);
    while factor > 1
        && mixed_presentation_hz(source_hz, unique_hz, factor) > display_hz * (1.0 + VIDEO_RATE_MATCH_TOLERANCE)
    {
        factor -= 1;
    }
    factor
}

/// The display rate Auto may fill: `headroom` of the capacity, or the whole capacity when only that fits the 2x
/// floor.
pub fn auto_display_budget_hz(source_hz: f64, display_hz: f64, headroom: f64) -> f64 {
    let reserved = display_hz * headroom;
    let minimum = source_hz * 2.0;
    let reserved_fits = minimum <= reserved * (1.0 + VIDEO_RATE_MATCH_TOLERANCE);
    let full_fits = minimum <= display_hz * (1.0 + VIDEO_RATE_MATCH_TOLERANCE);
    if !reserved_fits && full_fits {
        display_hz
    } else {
        reserved
    }
}

/// More frequent unique frames raise the load, so react at once; longer duplicate-heavy intervals unlock work
/// gradually.
pub fn update_unique_interval(interval_ms: f64, sample_ms: f64, minimum_ms: f64) -> f64 {
    if !(interval_ms.is_finite() && interval_ms > 0.0) {
        return sample_ms;
    }
    let bounded = sample_ms.max(minimum_ms);
    if bounded < interval_ms {
        bounded
    } else {
        interval_ms * 0.85 + bounded * 0.15
    }
}

#[derive(Default, Debug, Clone, Copy)]
struct Transition {
    samples: u32,
    direction: i8,
}

#[derive(Debug, Clone)]
pub struct SourceEstimator {
    arrival_late_ms: f64,
    decoded_ms: f64,
    samples: Vec<f64>,
    /// Eight samples came in since the start or the last reset (`measured_hz`).
    measured: bool,
    transition: Transition,
    wall_ms: f64,
    unique_ms: f64,
    last_unique_at: Option<f64>,
    last_arrival: Option<f64>,
    sched_t: Option<f64>,
    /// How far the schedule clock moved on the last frame: the interval its in-betweens are spread over.
    sched_step_ms: Option<f64>,
    /// The last frame's timestamp jumped further ahead of its arrival than the clock follows (a clip that loops): the
    /// clock took the arrival's step, not the timestamp's.
    stamp_jumped: bool,
    raw: std::collections::VecDeque<f64>,
    /// The latest intervals over `TRANSITION_SPAN_MS`.
    recent: std::collections::VecDeque<f64>,
    /// The last two seconds of (arrival, timestamp step): how fast frames really come against their timestamps.
    steps: std::collections::VecDeque<(f64, f64)>,
    /// On the timestamp clock (`advance_clock_stamped`): per pair, how long after its first frame's time the second
    /// one came.
    pair_waits: std::collections::VecDeque<f64>,
    /// On the timestamp clock: how late frames come against it, on average.
    stamped_late_ms: f64,
    playback_rate: f64,
}

impl Default for SourceEstimator {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceEstimator {
    pub fn new() -> Self {
        SourceEstimator {
            arrival_late_ms: 0.0,
            decoded_ms: 42.0,
            samples: Vec::new(),
            measured: false,
            transition: Transition::default(),
            wall_ms: 42.0,
            unique_ms: 42.0,
            last_unique_at: None,
            last_arrival: None,
            sched_t: None,
            sched_step_ms: None,
            stamp_jumped: false,
            raw: std::collections::VecDeque::new(),
            recent: std::collections::VecDeque::new(),
            steps: std::collections::VecDeque::new(),
            pair_waits: std::collections::VecDeque::new(),
            stamped_late_ms: 0.0,
            playback_rate: 1.0,
        }
    }

    pub fn set_playback_rate(&mut self, rate: f64) {
        self.playback_rate = rate.abs().max(0.01);
    }

    pub fn playback_rate(&self) -> f64 {
        self.playback_rate
    }

    /// One decoded interval (media time between consecutive frames, per frame when frames were skipped). Returns
    /// true when a sustained rate change was accepted: the window is restarted on the new cadence.
    pub fn push_decoded(&mut self, sample_ms: f64) -> bool {
        self.raw.push_back(sample_ms);
        if self.raw.len() > 16 {
            self.raw.pop_front();
        }
        if !plausible_decoded_interval(sample_ms) {
            self.transition = Transition::default();
            return false;
        }
        let mut accepted = sample_ms;
        let mut transitioned = false;
        self.recent.push_back(sample_ms);
        let mut span: f64 = self.recent.iter().sum();
        while self.recent.len() > 1 && span - self.recent[0] >= TRANSITION_SPAN_MS {
            span -= self.recent.pop_front().expect("more than one interval");
        }
        let recent_ms = trimmed_mean(self.recent.iter().copied());
        // outliers stay in the window while undecided: dropping them biases short / long pairs to the long half
        let outside =
            self.samples.len() >= 8 && ((recent_ms - self.decoded_ms) / self.decoded_ms).abs() > TRANSITION_TOLERANCE;
        if outside {
            let direction = if recent_ms > self.decoded_ms { 1 } else { -1 };
            let t = &mut self.transition;
            if t.samples > 0 && t.direction == direction {
                t.samples += 1;
            } else {
                *t = Transition { samples: 1, direction };
            }
            if t.samples >= TRANSITION_SAMPLES {
                // the newer half of the window: the older one still holds intervals from before the change
                let mut half = 0.0;
                let keep = self.recent.iter().rev().take_while(|d| {
                    half += **d;
                    half - **d < TRANSITION_SPAN_MS / 2.0
                });
                let keep: Vec<f64> = keep.copied().collect();
                self.recent = keep.iter().rev().copied().collect();
                accepted = trimmed_mean(keep.into_iter());
                self.samples.clear();
                self.decoded_ms = accepted;
                self.transition = Transition::default();
                transitioned = true;
            }
        } else {
            self.transition = Transition::default();
        }
        self.samples.push(accepted);
        if self.samples.len() > WINDOW {
            self.samples.remove(0);
        }
        self.measured |= self.samples.len() >= 8;
        self.decoded_ms = estimate_source_cadence(&self.samples, self.decoded_ms).interval_ms;
        if transitioned {
            self.wall_ms = self.decoded_ms / self.playback_rate;
            self.unique_ms = self.wall_ms;
        }
        transitioned
    }

    /// The arrival of a frame on the host clock: the wall interval EMA. Returns the gap to the previous arrival.
    pub fn wall_sample(&mut self, now: f64) -> f64 {
        let dt = self.last_arrival.map_or(f64::INFINITY, |l| now - l);
        if plausible_frame_step(dt) {
            self.wall_ms = self.wall_ms * 0.9 + dt * 0.1;
        }
        self.last_arrival = Some(now);
        dt
    }

    /// How much later than the schedule clock frames arrive: a slowly decaying envelope of the recent worst case.
    pub fn arrival_late_ms(&self) -> f64 {
        self.arrival_late_ms
    }

    /// The PLL-smoothed schedule clock: decode jitter must not shake presentation. While frames arrive within one and
    /// a half display ticks (`tick_ms`) of it, it steps by each frame's timestamp step (`step_ms`, wall time) scaled by
    /// the recent real pace, and follows the arrivals only slowly; otherwise it steps by the arrival EMA. Both resync
    /// hard on seeks and stalls. Timestamps lead because arrivals land on the display's ticks, and an average of them
    /// drifts across the ticks.
    pub fn advance_clock(&mut self, now: f64, step_ms: Option<f64>, tick_ms: f64) -> f64 {
        self.pair_waits.clear();
        let step = step_ms.filter(|d| plausible_frame_step(*d));
        match step {
            Some(d) => {
                self.steps.push_back((now, d));
                while self.steps.front().is_some_and(|(t, _)| now - t > 2000.0) {
                    self.steps.pop_front();
                }
            }
            None => self.steps.clear(),
        }
        let pace = match (self.steps.front(), self.steps.len()) {
            (Some(&(first, _)), n) if n >= 8 && now - first >= 500.0 => {
                let stamped: f64 = self.steps.iter().skip(1).map(|(_, d)| d).sum();
                ((now - first) / stamped).clamp(0.5, 2.0)
            }
            _ => 1.0,
        };
        self.stamp_jumped = false;
        let t = match self.sched_t {
            Some(s) => {
                let stamped = step.map(|d| s + d * pace);
                self.stamp_jumped = stamped.is_some_and(|e| e - now > CLOCK_FOLLOW_MS);
                match stamped {
                    Some(expected) if (now - expected).abs() <= CLOCK_FOLLOW_MS && now - expected <= 1.5 * tick_ms => {
                        // timestamps space the frames; arrivals only correct a slow drift, so their bursts stay out
                        let gain = if now - expected < -1.5 * tick_ms { 0.05 } else { 0.02 };
                        expected + gain * (now - expected)
                    }
                    _ => {
                        let expected = s + self.wall_ms;
                        if (now - expected).abs() > CLOCK_FOLLOW_MS {
                            self.steps.clear();
                            now
                        } else {
                            expected + 0.08 * (now - expected)
                        }
                    }
                }
            }
            None => now,
        };
        self.sched_step_ms = self.sched_t.and_then(|s| self.plausible_step(t - s));
        self.sched_t = Some(t);
        self.arrival_late_ms = (self.arrival_late_ms * 0.99).max((now - t).clamp(0.0, 80.0));
        t
    }

    /// The schedule clock on the timestamps alone: each frame keeps its own step, so in-betweens placed on it move at
    /// the source's own pace however unevenly the frames come, and how late each comes against it is the delay's to
    /// cover (`pair_wait_ms`). It runs through the frame that came soonest against its timestamp: one that comes
    /// sooner moves it back, by the returned milliseconds, which the caller adds to the delay so nothing due moves.
    pub fn advance_clock_stamped(&mut self, now: f64, step_ms: Option<f64>) -> f64 {
        let stepped = self
            .sched_t
            .zip(step_ms.filter(|d| plausible_frame_step(*d)))
            .map(|(s, d)| s + d)
            .filter(|t| (-STAMPED_AHEAD_MS..STAMPED_BEHIND_MS).contains(&(now - t)));
        let back = stepped.map_or(0.0, |t| (t - now).max(0.0));
        match (self.sched_t, stepped) {
            (Some(s), Some(_)) => {
                for wait in self.pair_waits.iter_mut() {
                    *wait += back;
                }
                self.pair_waits.push_back(now - s + back);
                if self.pair_waits.len() > PAIR_WAIT_WINDOW {
                    self.pair_waits.pop_front();
                }
            }
            _ => {
                self.pair_waits.clear();
                self.stamped_late_ms = 0.0;
            }
        }
        let t = stepped.map_or(now, |t| t - back);
        self.stamped_late_ms = (self.stamped_late_ms + back) * 0.95 + (now - t) * 0.05;
        self.sched_step_ms = step_ms.filter(|_| stepped.is_some());
        self.sched_t = Some(t);
        self.steps.clear();
        self.arrival_late_ms = (self.arrival_late_ms * 0.99).max((now - t).clamp(0.0, 80.0));
        back
    }

    /// The wait the `share` of recent pairs stays within, on the timestamp clock: from the first frame's time to the
    /// arrival of the second, when the pair's in-betweens can first be made. None until eight pairs are in.
    pub fn pair_wait_ms(&self, share: f64) -> Option<f64> {
        if self.pair_waits.len() < 8 {
            return None;
        }
        let mut waits: Vec<f64> = self.pair_waits.iter().copied().collect();
        waits.sort_by(f64::total_cmp);
        Some(waits[((waits.len() - 1) as f64 * share).round() as usize])
    }

    /// On the timestamp clock: how late frames come against it, on average.
    pub fn stamped_late_ms(&self) -> f64 {
        self.stamped_late_ms
    }

    /// A frame is never due later than it came for smoothing's sake.
    pub fn clock_not_after(&mut self, now: f64) {
        if let Some(ahead) = self.sched_t.map(|t| t - now).filter(|d| *d > 0.0) {
            self.sched_step_ms = self.sched_step_ms.and_then(|d| self.plausible_step(d - ahead));
            self.sched_t = Some(now);
        }
    }

    fn plausible_step(&self, step_ms: f64) -> Option<f64> {
        (step_ms > 0.5 && step_ms < 3.0 * self.wall_ms).then_some(step_ms)
    }

    pub fn sched_step_ms(&self) -> Option<f64> {
        self.sched_step_ms
    }

    pub fn stamp_jumped(&self) -> bool {
        self.stamp_jumped
    }

    pub fn sched_t(&self) -> f64 {
        self.sched_t.unwrap_or(0.0)
    }

    pub fn reset_clock(&mut self) {
        self.sched_t = None;
        self.sched_step_ms = None;
        self.stamp_jumped = false;
        self.steps.clear();
        self.last_unique_at = None;
    }

    pub fn ready(&self) -> bool {
        self.samples.len() >= 8
    }

    /// The decoded cadence at the playback rate, once eight samples are in.
    pub fn source_hz(&self) -> Option<f64> {
        self.ready().then(|| self.playback_rate * 1000.0 / self.decoded_ms)
    }

    /// `source_hz` through rate changes, for the exact grid: the newer half of the window measured the new rate, and a
    /// grid that waited for eight more frames would show their pairs without in-betweens.
    pub fn measured_hz(&self) -> Option<f64> {
        self.measured.then(|| self.playback_rate * 1000.0 / self.decoded_ms)
    }

    pub fn auto_source_hz(&self) -> f64 {
        estimate_auto_source_hz(self.decoded_ms, &self.samples, self.wall_ms, self.playback_rate)
    }

    /// Whether the frames come one decoded interval apart. A browser playing 60 fps at 1.5x delivers two of every
    /// three frames (steps of one and two intervals), a variable-rate recording wanders: in-betweens at k / n between
    /// such frames move at an uneven pace, so they belong on a grid in media time.
    pub fn regular(&self) -> bool {
        let off = self.raw.iter().filter(|d| (**d - self.decoded_ms).abs() > 0.15 * self.decoded_ms).count();
        self.raw.len() < 8 || off * 4 < self.raw.len()
    }

    /// Whether the frames come further from an even pace than the display's ticks explain: a quarter of the recent
    /// intervals off the decoded interval by over a tick (`tick_ms`; a captured frame lands up to a tick after it was
    /// ready) and 5 % (a frame limiter's own timing). Frames of a regular source that land on the ticks (60 fps on
    /// 144 Hz: two ticks and three) are even; the long intervals of a rest do not count.
    pub fn uneven(&self, tick_ms: f64) -> bool {
        let moving: Vec<f64> = self.raw.iter().copied().filter(|d| *d > 0.5 && *d < REST_INTERVAL_MS).collect();
        let tolerance = tick_ms * self.playback_rate + 0.05 * self.decoded_ms;
        let off = moving.iter().filter(|d| (**d - self.decoded_ms).abs() > tolerance).count();
        moving.len() >= 8 && off * 4 >= moving.len()
    }

    pub fn decoded_ms(&self) -> f64 {
        self.decoded_ms
    }

    /// The decoded interval in wall time (at the playback rate).
    pub fn wall_pair_ms(&self) -> f64 {
        self.decoded_ms / self.playback_rate
    }

    /// The arrival interval EMA.
    pub fn wall_ms(&self) -> f64 {
        self.wall_ms
    }

    pub fn unique_ms(&self) -> f64 {
        self.unique_ms
    }

    /// A unique (not held) frame arrived: the unique-interval estimate. The first unique frame after a long
    /// frozen run has no usable sample and is admitted at the decoded cadence until evidence grows.
    pub fn note_unique(&mut self, now: f64) {
        let source_ms = self.wall_pair_ms();
        match self.last_unique_at.map(|l| now - l) {
            Some(du) if du > 5.0 && du < 500.0 => {
                self.unique_ms = update_unique_interval(self.unique_ms, du, source_ms);
            }
            _ => self.unique_ms = self.unique_ms.min(source_ms),
        }
        self.last_unique_at = Some(now);
    }

    /// A cut: the unique clock restarts here without a sample.
    pub fn mark_unique_at(&mut self, now: f64) {
        self.last_unique_at = Some(now);
    }

    /// A seek or a decoder gap: the clock and the arrival history go, the decoded cadence stays. A video keeps its
    /// frame rate across a seek, and relearning it would leave the first eight frames without in-betweens; another
    /// source with another rate is picked up as any rate change is.
    pub fn reset(&mut self) {
        let (rate, decoded, samples) = (self.playback_rate, self.decoded_ms, std::mem::take(&mut self.samples));
        let known = self.measured;
        *self = SourceEstimator::new();
        self.playback_rate = rate;
        if known {
            self.measured = true;
            self.decoded_ms = decoded;
            self.samples = samples;
            self.wall_ms = decoded / rate;
            self.unique_ms = self.wall_ms;
        }
    }
}
