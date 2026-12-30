//! A plan recorded in slices of about equal GPU time and submitted one at a time, so that the host's own work (a
//! present) goes between them on the queue instead of waiting behind the whole plan.

use super::readback::{MapLater, Readback};
use super::timing::TimedRun;
use crate::ops::params::GmatchParams;
use crate::ops::step::StepMeta;
use crate::{Gpu, Step};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

/// A compute step's kernel and grid: what the step costs does not depend on the buffers it binds.
pub type StepKey = (&'static str, (u32, u32, u32));

/// A sliced plan's compute steps with the GPU milliseconds each took, once read back.
pub type StepCosts = Readback<Vec<(StepKey, f64)>>;

/// WebGPU's limit on a query set.
const MAX_QUERIES: usize = 4096;
/// Workgroups along x of a part of a split step at least: fewer leave a GPU idle between the parts.
const MIN_PART_GROUPS: u32 = 32;

pub fn step_key(step: &Step) -> Option<StepKey> {
    match step {
        Step::Compute { pipe, groups, .. } => Some((*pipe, *groups)),
        Step::Copy { .. } => None,
    }
}

/// The cost of each step of `plan` for `slice_ends`: its kernel's on its grid from `costs`, else the kernel's on
/// another grid scaled by the workgroups, else the mean of `costs` (1 with nothing known); 0 for a copy.
pub fn step_weights(plan: &[Step], costs: &HashMap<StepKey, f64>) -> Vec<f64> {
    let mean = if costs.is_empty() { 1.0 } else { costs.values().sum::<f64>() / costs.len() as f64 };
    let groups = |g: (u32, u32, u32)| g.0 as f64 * g.1 as f64 * g.2 as f64;
    let mut per_group: HashMap<&str, (f64, f64)> = HashMap::new();
    for ((pipe, g), ms) in costs {
        let e = per_group.entry(*pipe).or_default();
        *e = (e.0 + ms, e.1 + groups(*g));
    }
    let scaled = |(pipe, g): StepKey| per_group.get(pipe).filter(|r| r.1 > 0.0).map(|r| r.0 / r.1 * groups(g));
    plan.iter()
        .map(|s| step_key(s).map_or(0.0, |k| costs.get(&k).copied().or_else(|| scaled(k)).unwrap_or(mean)))
        .collect()
}

/// `step` as up to `parts` dispatches over ranges of its workgroups, the same output; None for a step that runs whole.
/// Only FlyHighFG2's global match is cut: one dispatch of every cell against every cell, at a large internal size most
/// of the pair stage by itself, its workgroups along x independent queries.
pub(crate) fn split_step(gpu: &Gpu, step: &Step, parts: u32) -> Option<Vec<Step>> {
    let Step::Compute { pipe: pipe @ "gmatch", groups, meta, .. } = step else { return None };
    let n = parts.min(groups.0 / MIN_PART_GROUPS);
    if n < 2 || !meta.rebindable {
        return None;
    }
    let p: GmatchParams = bytemuck::try_pod_read_unaligned(&meta.params).ok()?;
    (0..n)
        .map(|i| {
            let (x0, x1) = (groups.0 * i / n, groups.0 * (i + 1) / n);
            let params = bytemuck::bytes_of(&GmatchParams { x0, ..p }).to_vec();
            let pb = Rc::new(gpu.small(&params)?);
            let bg = gpu.rebind(pipe, &meta.bindings, &meta.buffers, Some(&pb));
            let meta = StepMeta {
                bindings: meta.bindings.clone(),
                params,
                params_buffer: Some(pb),
                buffers: meta.buffers.clone(),
                rebindable: true,
            };
            Some(Step::Compute { pipe, bg, groups: (x1 - x0, groups.1, groups.2), meta: Rc::new(meta) })
        })
        .collect()
}

/// Where to cut a plan into `n` slices of about equal cost, given the cost of each step (a copy 0): the end of each
/// slice, the last one `weights.len()`. A slice ends after a compute step, so a plan with fewer gets fewer slices.
pub fn slice_ends(weights: &[f64], n: usize) -> Vec<usize> {
    let computes: Vec<usize> = (0..weights.len()).filter(|&i| weights[i] > 0.0).collect();
    let n = n.min(computes.len()).max(1);
    let total: f64 = weights.iter().sum();
    let mut acc = 0.0;
    let mut next = 0;
    let mut prefix = Vec::with_capacity(computes.len());
    for &c in &computes {
        acc += weights[next..=c].iter().sum::<f64>();
        next = c + 1;
        prefix.push(acc);
    }
    let mut ends = Vec::with_capacity(n);
    let mut from = 0;
    for k in 1..n {
        let target = total * k as f64 / n as f64;
        // each slice after this one keeps a compute step
        let last = computes.len() - (n - k);
        let off = |j: &usize| (prefix[*j] - target).abs();
        let j = (from..last).min_by(|a, b| off(a).total_cmp(&off(b))).unwrap_or(from);
        ends.push(computes[j] + 1);
        from = j + 1;
    }
    ends.push(weights.len());
    ends
}

/// How the slices of a plan are timed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SliceTiming {
    None,
    /// The GPU time of all the slices together (the run of a timed push).
    Total,
    /// The GPU time of each compute step, in a pass of its own (`StepCosts`).
    Steps,
}

/// A plan recorded in slices, submitted one at a time (`next`) or all that are left at once (`flush`). Dropped, the
/// slices not submitted are dropped with their timing.
pub(crate) struct Slices {
    queue: wgpu::Queue,
    left: VecDeque<wgpu::CommandBuffer>,
    after: Option<MapLater>,
}

impl Slices {
    pub(crate) fn left(&self) -> usize {
        self.left.len()
    }

    /// Submits the next slice; true when none is left.
    pub(crate) fn next(&mut self) -> bool {
        if let Some(cb) = self.left.pop_front() {
            self.queue.submit(Some(cb));
        }
        if self.left.is_empty() {
            if let Some(m) = self.after.take() {
                m.start();
            }
        }
        self.left.is_empty()
    }

    pub(crate) fn flush(mut self) {
        if !self.left.is_empty() {
            self.queue.submit(self.left.drain(..));
        }
        if let Some(m) = self.after.take() {
            m.start();
        }
    }
}

impl Gpu {
    /// `plan` cut at `ends` (`slice_ends`), recorded now and submitted with `Slices`. Timed per `timing` where the
    /// device has timestamp queries it resolves at once (not Metal's deferred resolve).
    pub(crate) fn record_slices(
        &self,
        plan: &[Step],
        ends: &[usize],
        timing: SliceTiming,
    ) -> (Slices, Option<TimedRun>, Option<StepCosts>) {
        let computes = plan.iter().filter(|s| matches!(s, Step::Compute { .. })).count();
        let queries = match timing {
            SliceTiming::None => 0,
            SliceTiming::Total => 2 * ends.len(),
            SliceTiming::Steps => 2 * computes,
        };
        let timed = queries > 0 && queries <= MAX_QUERIES && self.timestamps && !self.defer_timing_resolve();
        let stamps = timed.then(|| {
            let qs = self.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("fh_slice_timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: queries as u32,
            });
            let buffer = |usage| {
                self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("fh_slice_timing"),
                    size: 8 * queries as u64,
                    usage,
                    mapped_at_creation: false,
                })
            };
            let resolve = buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
            let stage = buffer(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
            (qs, resolve, stage)
        });
        let mut left = VecDeque::with_capacity(ends.len());
        let mut start = 0;
        let mut step_query = 0;
        for (i, &end) in ends.iter().enumerate() {
            let part = &plan[start..end];
            let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            match (&stamps, timing) {
                (Some((qs, ..)), SliceTiming::Total) => {
                    self.encode_plan_query_range(&mut enc, part, Some((qs, 2 * i as u32)))
                }
                (Some((qs, ..)), SliceTiming::Steps) => {
                    for step in part {
                        match step {
                            Step::Copy { .. } => self.encode_plan(&mut enc, std::slice::from_ref(step)),
                            Step::Compute { pipe, bg, groups, .. } => {
                                let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                                    label: None,
                                    timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                                        query_set: qs,
                                        beginning_of_pass_write_index: Some(step_query),
                                        end_of_pass_write_index: Some(step_query + 1),
                                    }),
                                });
                                cp.set_pipeline(&self.pipeline(pipe));
                                cp.set_bind_group(0, bg, &[]);
                                cp.dispatch_workgroups(groups.0, groups.1, groups.2);
                                step_query += 2;
                            }
                        }
                    }
                }
                _ => self.encode_plan(&mut enc, part),
            }
            if i + 1 == ends.len() {
                if let Some((qs, resolve, stage)) = &stamps {
                    enc.resolve_query_set(qs, 0..queries as u32, resolve, 0);
                    enc.copy_buffer_to_buffer(resolve, 0, stage, 0, 8 * queries as u64);
                }
            }
            left.push_back(enc.finish());
            start = end;
        }
        let (mut run, mut costs, mut after) = (None, None, None);
        if let Some((_, _, stage)) = stamps {
            let period = self.queue.get_timestamp_period() as f64;
            if timing == SliceTiming::Total {
                let (later, wait) = MapLater::new(stage.clone());
                run = Some(TimedRun::sliced(self, stage, wait, ends.len() as u32));
                after = Some(later);
            } else {
                let keys: Vec<StepKey> = plan.iter().filter_map(step_key).collect();
                let decode = Box::new(move |d: &[u8]| {
                    let ts: &[u64] = bytemuck::cast_slice(d);
                    let ms = |i: usize| ts[2 * i + 1].wrapping_sub(ts[2 * i]) as f64 * period / 1e6;
                    keys.iter().enumerate().map(|(i, k)| (*k, ms(i))).collect()
                });
                let (rb, later) = Readback::later(stage, decode);
                costs = Some(rb);
                after = Some(later);
            }
        }
        (Slices { queue: self.queue.clone(), left, after }, run, costs)
    }
}

#[cfg(test)]
mod tests {
    use super::slice_ends;

    #[test]
    fn slices_take_about_equal_shares_and_end_after_a_compute_step() {
        assert_eq!(slice_ends(&[1.0; 8], 4), vec![2, 4, 6, 8]);
        assert_eq!(slice_ends(&[1.0; 8], 1), vec![8]);
        // one heavy step is a slice of its own; the rest share what is left
        assert_eq!(slice_ends(&[1.0, 1.0, 6.0, 1.0, 1.0], 3), vec![2, 3, 5]);
        // copies (0) never end a slice: a cut lands after the compute step before them
        assert_eq!(slice_ends(&[1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0], 2), vec![4, 7]);
        // more slices than compute steps: one compute step each
        assert_eq!(slice_ends(&[0.0, 2.0, 0.0, 3.0], 5), vec![2, 4]);
        assert_eq!(slice_ends(&[0.0, 0.0], 3), vec![2]);
        assert_eq!(slice_ends(&[], 3), vec![0]);
        // every slice keeps a compute step even when the heavy ones come last
        let ends = slice_ends(&[0.1, 0.1, 0.1, 5.0, 5.0, 5.0], 4);
        assert_eq!(ends.len(), 4);
        assert!(ends.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(ends, vec![3, 4, 5, 6]);
    }
}
