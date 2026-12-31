use std::time::Duration;

use raw_window_handle::RawDisplayHandle;

use super::super::monitor_facts::Monitor;

const RARELY: Duration = Duration::from_secs(60);

pub struct Eyes;

impl Eyes {
    pub fn new(_: isize, _: Option<RawDisplayHandle>) -> Self {
        Self
    }

    pub fn look(&mut self) -> Option<Monitor> {
        None
    }

    pub fn pause(&self, _: Option<&Monitor>) -> Duration {
        RARELY
    }
}
