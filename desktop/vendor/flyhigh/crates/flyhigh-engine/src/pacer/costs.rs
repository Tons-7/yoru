//! The GPU cost of one stage (pair, mid, present) as the scheduler believes it.
use std::collections::VecDeque;

/// Median of the last 16 timestamp samples with fast attack and slow release: GPU timestamps exclude queue backlog,
/// so a slower sample is real work and must tighten admission at once; relaxation is gradual so one fast scene does
/// not re-inflate the factor. Exception: once the last [`RollingCost::SPIKE_OVER_AFTER`] samples all sit far under
/// the value, the older ones came from a GPU busy with other work and are forgotten.
#[derive(Default, Debug, Clone)]
pub struct RollingCost {
    samples: VecDeque<f64>,
    value: f64,
}

impl RollingCost {
    /// Samples above this are measurement artefacts (a timestamp pair spanning a stall) and are ignored.
    pub const MAX_SAMPLE_MS: f64 = 80.0;
    /// Samples in a row under the value divided by [`RollingCost::SPIKE_RATIO`] that end a spike.
    pub const SPIKE_OVER_AFTER: usize = 3;
    /// How far under the value those samples must be: further than a scene's own spread of costs.
    pub const SPIKE_RATIO: f64 = 3.0;

    pub fn push(&mut self, ms: f64) {
        if !(ms > 0.0 && ms <= Self::MAX_SAMPLE_MS) {
            return;
        }
        self.samples.push_back(ms);
        if self.samples.len() > 16 {
            self.samples.pop_front();
        }
        let fresh = Self::SPIKE_OVER_AFTER;
        if self.value > 0.0
            && self.samples.len() >= fresh
            && self.samples.iter().rev().take(fresh).all(|&s| s * Self::SPIKE_RATIO < self.value)
        {
            self.samples.drain(..self.samples.len() - fresh);
            self.value = self.samples.iter().copied().fold(0.0, f64::max);
            return;
        }
        let mut sorted: Vec<f64> = self.samples.iter().copied().collect();
        sorted.sort_by(f64::total_cmp);
        let median = sorted[(sorted.len() - 1) / 2];
        self.value = if self.value == 0.0 {
            median
        } else if ms > self.value {
            self.value * 0.5 + ms * 0.5
        } else {
            self.value * 0.9 + median * 0.1
        };
    }

    /// 0 until the first sample.
    pub fn value(&self) -> f64 {
        self.value
    }

    /// The value, or `seed` until the first sample.
    pub fn or(&self, seed: f64) -> f64 {
        if self.value > 0.0 {
            self.value
        } else {
            seed
        }
    }

    pub fn reset(&mut self) {
        self.samples.clear();
        self.value = 0.0;
    }
}
