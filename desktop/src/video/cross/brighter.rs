pub use super::brighter_facts::Status;
use super::film::Film;
use super::gpu::{Gpu, Target, View};
use super::monitor_facts::Monitor;

const WINDOWS_ONLY: &str = "Needs Windows and an NVIDIA RTX graphics card.";

type Size = (u32, u32);

pub struct Brighter {
    on: bool,
}

impl Brighter {
    pub fn new() -> Self {
        Self { on: false }
    }

    pub fn set(&mut self, _: &Gpu, on: bool, _: Option<Monitor>, _: &Film) -> bool {
        self.on = on;
        false
    }

    pub fn status(&self) -> Status {
        if self.on { Status::Not(WINDOWS_ONLY.into()) } else { Status::Off }
    }

    pub fn is_on(&self) -> bool {
        false
    }

    pub fn run(&mut self, _: &Gpu, _: &Film, _: (&View, Size), _: Size) {}

    pub fn draw(&self, _: &Gpu, _: &Film, _: Size) -> Option<Target> {
        None
    }

    pub fn finish(&self, _: &Gpu, _: &Film, _: &Target) {}
}
