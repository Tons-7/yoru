//! GPU time of a plan through timestamp queries: blocking, asynchronous and per-step profiles.

use crate::{map_read, Gpu, MapWait, Step};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

const TIMING_SLOTS: usize = 4;
const TIMING_BYTES: u64 = 32;
const MAX_BUDGET_BATCHES: usize = 64;
/// The most times `wall_batch` doubles its runs to outweigh the queue's report lag.
#[cfg(not(target_arch = "wasm32"))]
const WALL_MAX_SCALE: usize = 16;

pub(crate) struct TimingPool {
    queries: Option<wgpu::QuerySet>,
    resolve: wgpu::Buffer,
    slots: [Arc<TimingSlot>; TIMING_SLOTS],
}

struct TimingSlot {
    stage: wgpu::Buffer,
    device: wgpu::Device,
    queries: Option<wgpu::QuerySet>,
    busy: AtomicBool,
}

struct TimingLease {
    slot: Arc<TimingSlot>,
    mapping: bool,
}

impl Drop for TimingLease {
    fn drop(&mut self) {
        if self.mapping {
            // HACK: a cancel may race a failed map that already unmapped the buffer; swallow the validation error
            let _cancel = self.slot.device.push_error_scope(wgpu::ErrorFilter::Validation);
            self.slot.stage.unmap();
        }
        self.slot.busy.store(false, Ordering::Release);
    }
}

#[derive(Default)]
pub(crate) enum TimingState {
    #[default]
    Cold,
    Checking(Pin<Box<dyn Future<Output = Option<TimingPool>>>>),
    Ready(TimingPool),
    Unavailable,
}

impl TimingState {
    fn pool(&mut self, device: &wgpu::Device, deferred: bool) -> Option<&TimingPool> {
        if matches!(self, Self::Cold) {
            let oom = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
            let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
            let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let buffer = |label, usage| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: TIMING_BYTES,
                    usage,
                    mapped_at_creation: false,
                })
            };
            let queries = || {
                device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("fh_live_timestamps"),
                    ty: wgpu::QueryType::Timestamp,
                    count: 4,
                })
            };
            let pool = TimingPool {
                queries: (!deferred).then(queries),
                resolve: buffer("fh_timing_resolve", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
                slots: std::array::from_fn(|_| {
                    Arc::new(TimingSlot {
                        stage: buffer(
                            "fh_timing_readback",
                            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        ),
                        device: device.clone(),
                        queries: deferred.then(queries),
                        busy: AtomicBool::new(false),
                    })
                }),
            };
            let (validation, internal, oom) = (validation.pop(), internal.pop(), oom.pop());
            *self = Self::Checking(Box::pin(async move {
                let (validation, internal, oom) = (validation.await, internal.await, oom.await);
                (validation.is_none() && internal.is_none() && oom.is_none()).then_some(pool)
            }));
        }
        if let Self::Checking(check) = self {
            match check.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
                Poll::Pending => return None,
                Poll::Ready(Some(pool)) => *self = Self::Ready(pool),
                Poll::Ready(None) => *self = Self::Unavailable,
            }
        }
        match self {
            Self::Ready(pool) => Some(pool),
            _ => None,
        }
    }
}

impl Gpu {
    pub(crate) fn defer_timing_resolve(&self) -> bool {
        cfg!(target_os = "macos") && self.adapter.get_info().backend == wgpu::Backend::Metal
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn gpu_time_ms(&self, plan: &[Step]) -> f64 {
        self.gpu_time_ms_n(plan, 60)
    }
    #[cfg(not(target_arch = "wasm32"))]
    pub fn gpu_time_ms_n(&self, plan: &[Step], reps: usize) -> f64 {
        pollster::block_on(self.gpu_time_ms_async(plan, reps))
    }
    pub async fn gpu_time_ms_async(&self, plan: &[Step], reps: usize) -> f64 {
        if !self.timestamps {
            return f64::NAN;
        }
        #[cfg(target_os = "macos")]
        if self.defer_timing_resolve() {
            return (0..reps)
                .filter_map(|_| self.begin_timed(plan).and_then(|r| r.block_parts(self)).map(|p| p.total_ms))
                .reduce(f64::min)
                .unwrap_or(f64::NAN);
        }
        let qs = self.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        });
        let resolve = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let stage = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let period = self.queue.get_timestamp_period() as f64; // ns per tick
        let mut best = f64::INFINITY;
        for _ in 0..reps {
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            if self.ts_inside {
                enc.write_timestamp(&qs, 0);
                self.encode_plan(&mut enc, plan);
                enc.write_timestamp(&qs, 1);
            } else {
                self.encode_plan_ts(&mut enc, plan, Some(&qs));
            }
            enc.resolve_query_set(&qs, 0..2, &resolve, 0);
            enc.copy_buffer_to_buffer(&resolve, 0, &stage, 0, 16);
            self.queue.submit(Some(enc.finish()));
            let fut = map_read(&stage);
            #[cfg(not(target_arch = "wasm32"))]
            super::readback::quiet_wait(&self.device, &self.queue);
            if fut.await.is_err() {
                return f64::NAN;
            }
            let ms = {
                let data = stage.slice(..).get_mapped_range().unwrap();
                let ts: &[u64] = bytemuck::cast_slice(&data);
                ts[1].wrapping_sub(ts[0]) as f64 * period / 1e6
            };
            stage.unmap();
            if ms > 0.0 && ms < best {
                best = ms;
            }
        }
        best
    }
    /// `time_for_budget_ms_async` with GPU timestamps only: NaN on a device without them.
    pub async fn gpu_time_for_budget_ms_async(&self, plan: &[Step], batch: usize, budget_ms: f64, ramp_ms: f64) -> f64 {
        self.time_for_budget_ms_async(plan, batch, budget_ms, ramp_ms, &|| f64::NAN).await
    }

    /// The GPU time of `plan` for a test against `budget_ms`: batches of `batch` runs submitted back to back until the
    /// best run fits the budget or, after `ramp_ms` of GPU time, a batch improves it by less than 2 %; the best run,
    /// NaN when the device cannot time. A GPU that idled runs at lower clocks for a few hundred milliseconds of load,
    /// several times slower, and a time within the budget there only shrinks once they are up. Without timestamp
    /// queries a batch is timed by the host's clock `now` (milliseconds) instead (`wall_batch`); NaN when it gives
    /// none. `budget_timing` takes the same steps one at a time.
    pub async fn time_for_budget_ms_async(
        &self,
        plan: &[Step],
        batch: usize,
        budget_ms: f64,
        ramp_ms: f64,
        now: &dyn Fn() -> f64,
    ) -> f64 {
        let mut timing = self.budget_timing(batch, budget_ms, ramp_ms);
        loop {
            match timing.step(self, plan, batch, now) {
                Timing::Done(ms) => return ms,
                Timing::Working => {}
                Timing::Waiting => self.gpu_done().await,
            }
        }
    }

    /// `time_for_budget_ms_async` taken one step at a time (`BudgetTiming::step`).
    pub fn budget_timing(&self, batch: usize, budget_ms: f64, ramp_ms: f64) -> BudgetTiming {
        BudgetTiming {
            batch: batch.max(1),
            budget_ms,
            ramp_ms,
            best: f64::INFINITY,
            spent: 0.0,
            batches: 0,
            runs: None,
        }
    }

    /// Until the work submitted so far is done: native waits for the device, the browser for the queue's report.
    pub(crate) async fn gpu_done(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.wait();
        #[cfg(target_arch = "wasm32")]
        super::readback::queue_done(&self.queue).await;
    }

    /// The time of one run of `plan` by the host's clock `now`: `n` runs and `2 n` runs in a submit each, timed from
    /// the submit's return to the queue's report that the work is done, and the difference shared by the `n` runs more.
    /// What a submit costs once (the report's lag, the first run after the GPU waited) drops out; the gaps between
    /// the runs count, so it is no less than their GPU time but by the clock's noise. While the once-per-submit part is
    /// larger than the `n` runs, its noise would be their time: `n` doubles, up to `WALL_MAX_SCALE` times. None when
    /// the clock gives no time.
    #[cfg(not(target_arch = "wasm32"))]
    async fn wall_batch(&self, plan: &[Step], n: usize, now: &dyn Fn() -> f64) -> Option<Vec<f64>> {
        if !now().is_finite() {
            return None;
        }
        let mut runs = n;
        loop {
            let mut took = [0.0; 2];
            for (k, count) in [runs, 2 * runs].into_iter().enumerate() {
                let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                for _ in 0..count {
                    self.encode_plan(&mut enc, plan);
                }
                // the CPU's recording and checks of the submit come before the GPU can start, and are not its time
                self.queue.submit(Some(enc.finish()));
                let t = now();
                let done = crate::queue_done(&self.queue);
                super::readback::quiet_wait(&self.device, &self.queue);
                done.await;
                took[k] = now() - t;
            }
            let ms = (took[1] - took[0]) / runs as f64;
            let once = took[0] - runs as f64 * ms;
            let timed = ms > 0.0 && once <= runs as f64 * ms;
            if timed || runs >= n * WALL_MAX_SCALE {
                // a time for every run, so the ramp counts the GPU time all of them spent
                return (ms > 0.0).then(|| vec![ms; 3 * runs]);
            }
            runs *= 2;
        }
    }

    // submits now: an async export would submit in a microtask, after the host's next submit
    pub fn begin_timed(&self, plan: &[Step]) -> Option<TimedRun> {
        self.begin_timed_parts(&[], plan)
    }

    pub(crate) fn begin_timed_parts(&self, setup: &[Step], plan: &[Step]) -> Option<TimedRun> {
        let has_compute = |steps: &[Step]| steps.iter().any(|s| matches!(s, Step::Compute { .. }));
        let can_time = |steps: &[Step]| self.ts_inside || has_compute(steps);
        if !self.timestamps || plan.is_empty() || !can_time(plan) || (!setup.is_empty() && !can_time(setup)) {
            return None;
        }
        let deferred = self.defer_timing_resolve();
        let mut timing = self.timing.borrow_mut();
        let pool = timing.pool(&self.device, deferred)?;
        let mut lease = pool.slots.iter().find_map(|slot| {
            slot.busy
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .ok()
                .map(|_| TimingLease { slot: slot.clone(), mapping: false })
        })?;
        let queries = lease.slot.queries.as_ref().or(pool.queries.as_ref())?;
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let mut section = |steps, index| {
            if has_compute(steps) {
                self.encode_plan_query_range(&mut enc, steps, Some((queries, index)));
            } else {
                enc.write_timestamp(queries, index);
                self.encode_plan(&mut enc, steps);
                enc.write_timestamp(queries, index + 1);
            }
        };
        let has_setup = !setup.is_empty();
        let index = if has_setup {
            section(setup, 0);
            2
        } else {
            0
        };
        section(plan, index);
        let count = index + 2;
        let read = if deferred {
            // Metal can resolve a counter before its samples are visible: resolve separately once sampling completes
            self.queue.submit(Some(enc.finish()));
            TimingRead::Deferred(DeferredResolve {
                ready: super::readback::queue_done(&self.queue),
                device: self.device.clone(),
                queue: self.queue.clone(),
                queries: queries.clone(),
                resolve: pool.resolve.clone(),
                count,
            })
        } else {
            record_readback(&mut enc, queries, &pool.resolve, &lease.slot.stage, count);
            self.queue.submit(Some(enc.finish()));
            lease.mapping = true;
            TimingRead::Mapping(map_read(&lease.slot.stage))
        };
        Some(TimedRun { lease, read, period: self.queue.get_timestamp_period() as f64, has_setup, sections: 1 })
    }

    pub(crate) fn submit_optional_timing(&self, setup: &[Step], plan: &[Step], timed: bool) -> Option<TimedRun> {
        if timed {
            if let Some(run) = self.begin_timed_parts(setup, plan) {
                return Some(run);
            }
        }
        self.replay(setup);
        self.replay(plan);
        None
    }
    // a pass per step for the timestamps adds gaps: the shares are right, the sum exceeds replay time
    pub fn profile_plan(&self, plan: &[Step]) -> Vec<(String, f64)> {
        if !self.ts_inside {
            println!("  (no encoder-level timestamp queries on this device: per-op profile unavailable)");
            return Vec::new();
        }
        let n = plan.len() as u32;
        let qs = self.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: n + 1,
        });
        let bytes = ((n + 1) * 8) as u64;
        let resolve = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let stage = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let period = self.queue.get_timestamp_period() as f64;
        const REPS: usize = 20;
        let mut acc: Vec<f64> = vec![0.0; plan.len()];
        for _ in 0..REPS {
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            for (i, st) in plan.iter().enumerate() {
                enc.write_timestamp(&qs, i as u32);
                match st {
                    Step::Copy { src, so, dst, dof, size } => {
                        enc.copy_buffer_to_buffer(src.raw(), src.offset() + *so, dst.raw(), dst.offset() + *dof, *size)
                    }
                    Step::Compute { pipe, bg, groups, .. } => {
                        let mut cp = enc
                            .begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: None });
                        cp.set_pipeline(&self.pipeline(pipe));
                        cp.set_bind_group(0, bg, &[]);
                        cp.dispatch_workgroups(groups.0, groups.1, groups.2);
                    }
                }
            }
            enc.write_timestamp(&qs, n);
            enc.resolve_query_set(&qs, 0..n + 1, &resolve, 0);
            enc.copy_buffer_to_buffer(&resolve, 0, &stage, 0, bytes);
            self.queue.submit(Some(enc.finish()));
            let slice = stage.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
            super::readback::quiet_wait(&self.device, &self.queue);
            rx.recv().unwrap().unwrap();
            {
                let data = slice.get_mapped_range().unwrap();
                let ts: &[u64] = bytemuck::cast_slice(&data);
                for i in 0..plan.len() {
                    acc[i] += ts[i + 1].wrapping_sub(ts[i]) as f64 * period / 1e6;
                }
            }
            stage.unmap();
        }
        let mut top: Vec<(usize, f64)> = acc.iter().enumerate().map(|(i, a)| (i, a / REPS as f64)).collect();
        top.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        println!("  top steps (idx pipe groups ms): naive conv groups = (ceil(w/8), ceil(h/8), cout); fused = (np/nblk, pixels/16)");
        for (i, ms) in top.iter().take(14) {
            match &plan[*i] {
                Step::Compute { pipe, groups, .. } => println!(
                    "    #{:<3} {:<8} ({:>4},{:>4},{:>4})  {:>6.3} ms",
                    i, pipe, groups.0, groups.1, groups.2, ms
                ),
                Step::Copy { size, .. } => println!("    #{:<3} copy     {:>10} B           {:>6.3} ms", i, size, ms),
            }
        }
        let mut by: HashMap<String, f64> = HashMap::new();
        for (i, st) in plan.iter().enumerate() {
            let key = match st {
                Step::Copy { .. } => "copy".to_string(),
                Step::Compute { pipe, .. } => pipe.to_string(),
            };
            *by.entry(key).or_insert(0.0) += acc[i] / REPS as f64;
        }
        let mut v: Vec<(String, f64)> = by.into_iter().collect();
        v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        v
    }
}

pub struct TimedRun {
    lease: TimingLease,
    read: TimingRead,
    period: f64,
    has_setup: bool,
    /// Timestamp pairs whose times add up to the frame's: one, or one per slice of a sliced plan.
    sections: u32,
}

enum TimingRead {
    Mapping(MapWait),
    Deferred(DeferredResolve),
}

struct DeferredResolve {
    ready: super::readback::QueueWait,
    device: wgpu::Device,
    queue: wgpu::Queue,
    queries: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    count: u32,
}

fn record_readback(
    enc: &mut wgpu::CommandEncoder,
    queries: &wgpu::QuerySet,
    resolve: &wgpu::Buffer,
    stage: &wgpu::Buffer,
    count: u32,
) {
    enc.resolve_query_set(queries, 0..count, resolve, 0);
    enc.copy_buffer_to_buffer(resolve, 0, stage, 0, u64::from(count) * 8);
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimingParts {
    pub setup_ms: Option<f64>,
    pub frame_ms: f64,
    pub total_ms: f64,
}
impl TimedRun {
    /// The GPU time of a plan submitted in `sections` slices, each timed by a pair of timestamps resolved into `stage`
    /// with the last; `wait` is its mapping.
    pub(crate) fn sliced(gpu: &Gpu, stage: wgpu::Buffer, wait: MapWait, sections: u32) -> TimedRun {
        let slot =
            Arc::new(TimingSlot { stage, device: gpu.device.clone(), queries: None, busy: AtomicBool::new(true) });
        TimedRun {
            lease: TimingLease { slot, mapping: true },
            read: TimingRead::Mapping(wait),
            period: gpu.queue.get_timestamp_period() as f64,
            has_setup: false,
            sections,
        }
    }

    pub async fn finish(self) -> f64 {
        self.finish_parts().await.map_or(f64::NAN, |p| p.total_ms)
    }

    pub async fn finish_parts(self) -> Option<TimingParts> {
        self.finish_parts_impl(false).await
    }

    async fn finish_parts_impl(mut self, blocking: bool) -> Option<TimingParts> {
        let stage = &self.lease.slot.stage;
        let mapping = match self.read {
            TimingRead::Mapping(fut) => fut,
            TimingRead::Deferred(res) => {
                res.ready.await;
                let mut enc = res.device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
                record_readback(&mut enc, &res.queries, &res.resolve, stage, res.count);
                res.queue.submit(Some(enc.finish()));
                self.lease.mapping = true;
                let mapping = map_read(stage);
                if blocking && !super::readback::quiet_wait(&res.device, &res.queue) {
                    self.lease.mapping = false;
                    return None;
                }
                mapping
            }
        };
        if mapping.await.is_err() {
            self.lease.mapping = false;
            return None;
        }
        let parts = {
            let data = stage.slice(..).get_mapped_range().ok()?;
            let ts: &[u64] = bytemuck::cast_slice(&data);
            let ms = |i: usize| {
                let value = ts[i + 1].checked_sub(ts[i])? as f64 * self.period / 1e6;
                (value.is_finite() && value > 0.0).then_some(value)
            };
            let first = if self.has_setup { 2 } else { 0 };
            let frame = (0..self.sections as usize).map(|i| ms(first + 2 * i)).sum::<Option<f64>>();
            if self.has_setup {
                ms(0).zip(frame).map(|(setup, frame)| (Some(setup), frame))
            } else {
                frame.map(|frame| (None, frame))
            }
        };
        stage.unmap();
        self.lease.mapping = false;
        let (setup_ms, frame_ms) = parts?;
        Some(TimingParts { setup_ms, frame_ms, total_ms: setup_ms.unwrap_or(0.0) + frame_ms })
    }

    /// Native: poll the device and wait for the result.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn block(self, gpu: &Gpu) -> f64 {
        self.block_parts(gpu).map_or(f64::NAN, |p| p.total_ms)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn block_parts(self, gpu: &Gpu) -> Option<TimingParts> {
        gpu.wait();
        pollster::block_on(self.finish_parts_impl(true))
    }
}

/// What `BudgetTiming::step` did: nothing, as the GPU still has the runs (`Waiting`), a piece of the timing
/// (`Working`), or the last: the time (`Done`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    Waiting,
    Working,
    Done(f64),
}

/// `Gpu::time_for_budget_ms_async` in steps, for a host that keeps its other work going while a plan is timed: each
/// step submits runs of a batch, finds them back without waiting, or applies a batch's times.
pub struct BudgetTiming {
    batch: usize,
    budget_ms: f64,
    ramp_ms: f64,
    best: f64,
    spent: f64,
    batches: usize,
    runs: Option<BatchRuns>,
}

impl BudgetTiming {
    /// One step of timing `plan` (the same plan every step), with up to `ahead` runs of a batch on the GPU at once:
    /// the whole batch in one submit as `time_for_budget_ms_async` sends it, or 1, so the GPU never holds more than one
    /// run of it ahead of the host's other work. On a device without timestamp queries a step times a whole batch by
    /// the clock `now` and waits for it: the clock has to see the runs back to back.
    pub fn step(&mut self, gpu: &Gpu, plan: &[Step], ahead: usize, now: &dyn Fn() -> f64) -> Timing {
        if !gpu.timestamps {
            #[cfg(not(target_arch = "wasm32"))]
            let runs = pollster::block_on(gpu.wall_batch(plan, self.batch, now));
            // the browser module has no clock to give
            #[cfg(target_arch = "wasm32")]
            let runs = {
                let _ = (plan, now);
                None
            };
            return self.apply(runs);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if gpu.lost_reason().is_none() {
            let _ = gpu.device.poll(wgpu::PollType::Poll);
        }
        let runs = self.runs.get_or_insert_with(|| BatchRuns::new(gpu, self.batch));
        match runs.step(gpu, plan, self.batch, ahead) {
            BatchStep::Pending => Timing::Waiting,
            BatchStep::Sent => Timing::Working,
            BatchStep::Back(times) => {
                self.runs = None;
                self.apply(times)
            }
        }
    }

    fn apply(&mut self, runs: Option<Vec<f64>>) -> Timing {
        let Some(runs) = runs else { return Timing::Done(f64::NAN) };
        self.spent += runs.iter().sum::<f64>();
        let b = runs.iter().copied().fold(f64::INFINITY, f64::min);
        let improved = b < self.best * 0.98;
        self.best = self.best.min(b);
        self.batches += 1;
        let ramped = self.spent >= self.ramp_ms && !improved;
        if self.best <= self.budget_ms || ramped || self.batches == MAX_BUDGET_BATCHES {
            Timing::Done(self.best)
        } else {
            Timing::Working
        }
    }
}

enum BatchStep {
    Pending,
    Sent,
    /// the batch's run times, the runs without a time left out; None when no run has one
    Back(Option<Vec<f64>>),
}

/// A batch's runs on their way: in one query set resolved with the last run, or on Metal, which resolves a counter
/// only after its sampling completes, a timing slot per run, one run at a time.
enum BatchRuns {
    Queries {
        queries: wgpu::QuerySet,
        resolve: wgpu::Buffer,
        stage: wgpu::Buffer,
        sent: usize,
        last: Option<super::readback::QueueWait>,
        read: Option<MapWait>,
    },
    #[cfg(target_os = "macos")]
    Slots { started: usize, current: Option<Pin<Box<dyn Future<Output = Option<TimingParts>>>>>, times: Vec<f64> },
}

impl BatchRuns {
    fn new(gpu: &Gpu, n: usize) -> BatchRuns {
        #[cfg(target_os = "macos")]
        if gpu.defer_timing_resolve() {
            return BatchRuns::Slots { started: 0, current: None, times: Vec::new() };
        }
        let bytes = 16 * n as u64;
        let queries = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: 2 * n as u32,
        });
        let buffer = |usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes,
                usage,
                mapped_at_creation: false,
            })
        };
        let resolve = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let stage = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        BatchRuns::Queries { queries, resolve, stage, sent: 0, last: None, read: None }
    }

    fn step(&mut self, gpu: &Gpu, plan: &[Step], n: usize, ahead: usize) -> BatchStep {
        let mut cx = Context::from_waker(Waker::noop());
        match self {
            BatchRuns::Queries { queries, resolve, stage, sent, last, read } => {
                if let Some(read) = read {
                    return match Pin::new(read).poll(&mut cx) {
                        Poll::Pending => BatchStep::Pending,
                        Poll::Ready(Err(_)) => BatchStep::Back(None),
                        Poll::Ready(Ok(())) => BatchStep::Back(read_runs(gpu, stage)),
                    };
                }
                if last.as_mut().is_some_and(|l| Pin::new(l).poll(&mut cx).is_pending()) {
                    return BatchStep::Pending;
                }
                let mut enc = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
                let upto = n.min(*sent + ahead.max(1));
                for i in *sent as u32..upto as u32 {
                    if gpu.ts_inside {
                        enc.write_timestamp(queries, 2 * i);
                        gpu.encode_plan(&mut enc, plan);
                        enc.write_timestamp(queries, 2 * i + 1);
                    } else {
                        gpu.encode_plan_query_range(&mut enc, plan, Some((queries, 2 * i)));
                    }
                }
                *sent = upto;
                if upto == n {
                    enc.resolve_query_set(queries, 0..2 * n as u32, resolve, 0);
                    enc.copy_buffer_to_buffer(resolve, 0, stage, 0, 16 * n as u64);
                    gpu.queue.submit(Some(enc.finish()));
                    *read = Some(map_read(stage));
                } else {
                    gpu.queue.submit(Some(enc.finish()));
                    *last = Some(super::readback::queue_done(&gpu.queue));
                }
                BatchStep::Sent
            }
            #[cfg(target_os = "macos")]
            BatchRuns::Slots { started, current, times } => {
                if let Some(run) = current {
                    let Poll::Ready(parts) = run.as_mut().poll(&mut cx) else { return BatchStep::Pending };
                    times.extend(parts.map(|p| p.total_ms));
                    *current = None;
                }
                if *started == n {
                    return BatchStep::Back((!times.is_empty()).then(|| std::mem::take(times)));
                }
                *started += 1;
                // a run without a free slot goes without a time, as one without a timestamp does
                *current =
                    gpu.begin_timed(plan).map(|run| Box::pin(run.finish_parts()) as Pin<Box<dyn Future<Output = _>>>);
                BatchStep::Sent
            }
        }
    }
}

fn read_runs(gpu: &Gpu, stage: &wgpu::Buffer) -> Option<Vec<f64>> {
    let period = gpu.queue.get_timestamp_period() as f64;
    let runs: Vec<f64> = {
        let data = stage.slice(..).get_mapped_range().ok()?;
        let ts: &[u64] = bytemuck::cast_slice(&data);
        ts.as_chunks::<2>()
            .0
            .iter()
            .map(|t| t[1].wrapping_sub(t[0]) as f64 * period / 1e6)
            .filter(|&ms| ms > 0.0)
            .collect()
    };
    stage.unmap();
    (!runs.is_empty()).then_some(runs)
}
