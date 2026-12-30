//! `trace v1`: the host's events in JSON, so a recorded session replays through the Pacer bit for bit in a test.
//!
//! ```json
//! { "version": 1, "host": "firefox 159", "notes": "...", "events": [
//!   { "kind": "tick", "t": 16.7 },
//!   { "kind": "source", "t": 20.1, "id": 3, "pts": 41.7, "kind_of": "motion", "motion": 12.5 },
//!   { "kind": "cost", "t": 25.0, "stage": "mid", "ms": 1.8 },
//!   { "kind": "stall", "t": 900.0, "ms": 62.0 },
//!   { "kind": "mode_change", "t": 3000.0 }
//! ] }
//! ```
use super::{Frame, IntervalKind, Pacer, PacerOptions, PacerReport, Stage};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TraceEvent {
    Tick {
        t: f64,
    },
    Source {
        t: f64,
        id: u32,
        pts: f64,
        #[serde(default, rename = "kind_of")]
        kind: IntervalKind,
        #[serde(default)]
        motion: Option<f64>,
        #[serde(default)]
        skipped: u32,
    },
    Cost {
        t: f64,
        stage: Stage,
        ms: f64,
    },
    Stall {
        t: f64,
        ms: f64,
    },
    ModeChange {
        t: f64,
    },
    Reset {
        t: f64,
    },
    /// `set_options` while recording; a replay applies them at the same point.
    Options {
        t: f64,
        options: Box<PacerOptions>,
    },
    PairReady {
        t: f64,
    },
    Poll {
        t: f64,
    },
}

impl TraceEvent {
    pub fn t(&self) -> f64 {
        match self {
            TraceEvent::Tick { t }
            | TraceEvent::Source { t, .. }
            | TraceEvent::Cost { t, .. }
            | TraceEvent::Stall { t, .. }
            | TraceEvent::ModeChange { t }
            | TraceEvent::Reset { t }
            | TraceEvent::PairReady { t }
            | TraceEvent::Poll { t }
            | TraceEvent::Options { t, .. } => *t,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trace {
    pub version: u32,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub notes: String,
    /// The options the host ran with; a replay uses them unless given others.
    #[serde(default)]
    pub options: Option<PacerOptions>,
    pub events: Vec<TraceEvent>,
}

impl Trace {
    pub fn new(host: &str) -> Trace {
        Trace { version: 1, host: host.into(), notes: String::new(), options: None, events: Vec::new() }
    }

    pub fn from_json(text: &str) -> Result<Trace, String> {
        let t: Trace = serde_json::from_str(text).map_err(|e| format!("trace: {e}"))?;
        if t.version != 1 {
            return Err(format!("trace: version {} not supported, this engine reads 1", t.version));
        }
        Ok(t)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn duration_ms(&self) -> f64 {
        let first = self.events.first().map_or(0.0, TraceEvent::t);
        let last = self.events.last().map_or(0.0, TraceEvent::t);
        last - first
    }
}

/// One second of a replay.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Second {
    pub presents: u64,
    pub mids: u64,
    pub drops: u64,
    pub requests: u64,
    pub factor: u32,
    pub penalty: u32,
}

/// How long after its arrival each source frame reached the screen, from the third second of the trace on (the first
/// two are the start-up): the latency frame generation adds to the picture (the host's own capture and scanout come
/// on top).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Latency {
    pub mean_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    /// Source frames presented.
    pub frames: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Replay {
    pub report: PacerReport,
    pub seconds: Vec<Second>,
    pub factor_min: u32,
    pub factor_max: u32,
    pub penalty_max: u32,
    pub max_late_ms: f64,
    pub latency: Latency,
    /// How long after the arrival of the later of its two source frames each generated frame reached the screen.
    #[serde(default)]
    pub mid_latency: Latency,
}

/// GPU time a replay charges before a requested frame counts as generated (`replay_with`): one pair per source frame,
/// one frame per request, on a single queue, in the order a host submits them: a source frame's leftovers before its
/// pair. A re-time request costs nothing and is answered `Pacer::skipped`, as the Stream answers one on moving content
/// (`Generated::SourceIsEnough`); one on held frames would cost a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Compute {
    pub pair_ms: f64,
    pub mid_ms: f64,
}

impl Replay {
    /// Seconds after the first `skip` ones.
    pub fn steady(&self, skip: usize) -> &[Second] {
        &self.seconds[skip.min(self.seconds.len())..]
    }
}

/// Replays a trace through a Pacer standing in for the host: every request is generated at once (the real host
/// queues the blit behind the compute, so from the scheduler's view a submitted frame is a frame) and every present
/// happens on its tick. A pacer records such a trace itself with `Pacer::record`.
pub fn replay(trace: &Trace, opts: &PacerOptions) -> Result<Replay, super::OptionsError> {
    replay_with(trace, opts, None)
}

/// `replay`, optionally charging GPU time: with `compute`, a request is reported generated only once the queue has
/// worked through the pair of its source frame and the requests before it, so a presentation delay too short for the
/// work shows up as late fallbacks and drops.
pub fn replay_with(
    trace: &Trace,
    opts: &PacerOptions,
    compute: Option<Compute>,
) -> Result<Replay, super::OptionsError> {
    replay_host(trace, opts, Host { compute, ..Host::default() })
}

/// How a replay stands in for the host beyond the recorded calls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Host {
    /// GPU time charged before a request counts as generated (`replay_with`).
    pub compute: Option<Compute>,
    /// Calls `Pacer::pair_ready` after every source frame, for a trace recorded without it.
    pub pair_ready: bool,
    /// Presents between ticks: calls `Pacer::poll` when a frame is generated and at `Pacer::next_due_ms`, for a trace
    /// recorded without it.
    pub poll: bool,
}

struct Tally {
    t0: f64,
    arrivals: HashMap<u32, f64>,
    arrived: HashMap<u32, f64>,
    // the source frame each request and each generated output stand before
    of_request: HashMap<u64, u32>,
    of_output: HashMap<u32, u32>,
    latencies: Vec<f64>,
    mid_latencies: Vec<f64>,
    max_late: f64,
}

impl Tally {
    fn present(&mut self, t: f64, p: &super::Present, sec: &mut Second) {
        sec.presents += 1;
        if p.mid {
            sec.mids += 1;
        }
        self.max_late = self.max_late.max(p.late_ms);
        match (p.frame, p.mid) {
            (Frame::Source(id), false) => {
                if let Some(a) = self.arrivals.remove(&id) {
                    if a - self.t0 >= 2000.0 {
                        self.latencies.push(t - a);
                    }
                }
            }
            (Frame::Output(o), true) => {
                if let Some(a) = self.of_output.get(&o).and_then(|cur| self.arrived.get(cur)) {
                    if a - self.t0 >= 2000.0 {
                        self.mid_latencies.push(t - a);
                    }
                }
            }
            _ => {}
        }
    }
}

/// `replay_with` with more of the host's behaviour (`Host`).
pub fn replay_host(trace: &Trace, opts: &PacerOptions, host: Host) -> Result<Replay, super::OptionsError> {
    let mut pacer = Pacer::new(opts)?;
    let t0 = trace.events.first().map_or(0.0, TraceEvent::t);
    let mut tally = Tally {
        t0,
        arrivals: HashMap::new(),
        arrived: HashMap::new(),
        of_request: HashMap::new(),
        of_output: HashMap::new(),
        latencies: Vec::new(),
        mid_latencies: Vec::new(),
        max_late: 0.0,
    };
    let mut gpu_free = f64::NEG_INFINITY;
    let mut done: VecDeque<(f64, u64)> = VecDeque::new();
    let mut seconds: Vec<Second> = Vec::new();
    let mut outputs = 0u32;
    let mut factor_min = u32::MAX;
    let mut factor_max = 0;
    let mut penalty_max = 0;
    let (mut cursor, mut polled, mut changed) = (t0, f64::NEG_INFINITY, false);
    let second = |seconds: &mut Vec<Second>, now: f64| {
        let s = ((now - t0) / 1000.0).floor().max(0.0) as usize;
        while seconds.len() <= s {
            seconds.push(Second::default());
        }
        s
    };
    let mut generate = |pacer: &mut Pacer,
                        now: f64,
                        reqs: Vec<super::Request>,
                        sec: &mut Second,
                        tally: &mut Tally,
                        done: &mut VecDeque<(f64, u64)>,
                        gpu_free: &mut f64| {
        for r in reqs {
            sec.requests += 1;
            tally.of_request.insert(r.id, r.current);
            match host.compute {
                Some(_) if r.retime => pacer.skipped(r.id),
                Some(c) => {
                    *gpu_free = gpu_free.max(now) + c.mid_ms;
                    done.push_back((*gpu_free, r.id));
                }
                None => {
                    outputs = outputs.wrapping_add(1);
                    tally.of_output.insert(outputs, r.current);
                    pacer.generated(now, r.id, Frame::Output(outputs));
                }
            }
        }
    };
    let mut next_output = 0u32;
    for e in &trace.events {
        let now = e.t();
        loop {
            let gpu = done.front().map(|(at, _)| *at).filter(|at| *at <= now);
            let due = if host.poll {
                pacer.next_due_ms().map(|d| d.max(cursor)).filter(|d| *d <= now && (*d > polled || changed))
            } else {
                None
            };
            let at = match (gpu, due) {
                (Some(g), Some(d)) if d < g => d,
                (Some(g), _) => {
                    let (_, id) = done.pop_front().expect("gpu is the front's time");
                    next_output = next_output.wrapping_add(1);
                    let out = u32::MAX - next_output;
                    if let Some(cur) = tally.of_request.get(&id).copied() {
                        tally.of_output.insert(out, cur);
                    }
                    pacer.generated(g, id, Frame::Output(out));
                    if !host.poll {
                        continue;
                    }
                    g
                }
                (None, Some(d)) => d,
                (None, None) => break,
            };
            cursor = at;
            polled = at;
            let s = second(&mut seconds, at);
            let tick = pacer.poll(at);
            changed = tick.present.is_some();
            if let Some(p) = tick.present {
                tally.present(at, &p, &mut seconds[s]);
            }
            seconds[s].drops += tick.dropped as u64;
            generate(&mut pacer, at, tick.generate, &mut seconds[s], &mut tally, &mut done, &mut gpu_free);
        }
        cursor = now;
        changed = true;
        let s = second(&mut seconds, now);
        match *e {
            TraceEvent::Tick { t } => {
                let tick = pacer.display_tick(t);
                let sec = &mut seconds[s];
                if let Some(p) = tick.present {
                    tally.present(t, &p, sec);
                }
                sec.drops += tick.dropped as u64;
                sec.factor = tick.factor;
                sec.penalty = pacer.penalty();
                factor_min = factor_min.min(tick.factor);
                factor_max = factor_max.max(tick.factor);
                penalty_max = penalty_max.max(pacer.penalty());
                generate(&mut pacer, t, tick.generate, sec, &mut tally, &mut done, &mut gpu_free);
            }
            TraceEvent::Source { t, id, pts, kind, motion, skipped } => {
                tally.arrivals.insert(id, t);
                tally.arrived.insert(id, t);
                let flush = pacer.source_frame(t, super::SourceFrame { id, pts_ms: pts, kind, motion, skipped });
                generate(&mut pacer, t, flush, &mut seconds[s], &mut tally, &mut done, &mut gpu_free);
                if let Some(c) = host.compute {
                    gpu_free = gpu_free.max(t) + c.pair_ms;
                }
                if host.pair_ready {
                    let soon = pacer.pair_ready(t);
                    generate(&mut pacer, t, soon, &mut seconds[s], &mut tally, &mut done, &mut gpu_free);
                }
            }
            TraceEvent::PairReady { t } => {
                let soon = pacer.pair_ready(t);
                generate(&mut pacer, t, soon, &mut seconds[s], &mut tally, &mut done, &mut gpu_free);
            }
            TraceEvent::Poll { t } => {
                let tick = pacer.poll(t);
                if let Some(p) = tick.present {
                    tally.present(t, &p, &mut seconds[s]);
                }
                seconds[s].drops += tick.dropped as u64;
                generate(&mut pacer, t, tick.generate, &mut seconds[s], &mut tally, &mut done, &mut gpu_free);
            }
            TraceEvent::Cost { t, stage, ms } => {
                pacer.cost_sample(t, stage, ms);
            }
            TraceEvent::Stall { t, ms } => pacer.host_stall(t, ms),
            TraceEvent::ModeChange { t } => pacer.mode_change(t),
            TraceEvent::Reset { t } => pacer.reset(t),
            TraceEvent::Options { t, ref options } => pacer.set_options(t, options)?,
        }
    }
    if factor_min == u32::MAX {
        factor_min = 0;
    }
    let stats = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        match v.len() {
            0 => Latency::default(),
            n => Latency {
                mean_ms: v.iter().sum::<f64>() / n as f64,
                p95_ms: v[(n * 95 / 100).min(n - 1)],
                max_ms: v[n - 1],
                frames: n as u64,
            },
        }
    };
    Ok(Replay {
        report: pacer.report(),
        seconds,
        factor_min,
        factor_max,
        penalty_max,
        max_late_ms: tally.max_late,
        latency: stats(tally.latencies),
        mid_latency: stats(tally.mid_latencies),
    })
}
