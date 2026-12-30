use std::cell::Cell;
use std::time::{Duration, Instant};

pub const WAITS: Duration = Duration::from_millis(450);
pub const WAITS_FOR_A_SEASON: Duration = Duration::from_secs(4);
const LASTS: Duration = Duration::from_millis(240);
const COMES: f32 = 0.6;
const LEAVES: f32 = 0.3;

pub struct Swap {
    pub old: u64,
    until: Instant,
    since: Cell<Option<Instant>>,
}

fn eased(part: f32) -> f32 {
    let part = part.clamp(0., 1.);
    part * part * (3. - 2. * part)
}

fn mix(part: f32) -> (f32, f32) {
    (1. - eased((part - LEAVES) / (1. - LEAVES)), eased(part / COMES))
}

impl Swap {
    pub fn new(old: u64, waits: Duration) -> Self {
        Self { old, until: Instant::now() + waits, since: Cell::new(None) }
    }

    pub fn waits(&self) -> bool {
        self.since.get().is_none()
    }

    pub fn look(&self, ready: bool) {
        if self.waits() && (ready || Instant::now() >= self.until) {
            self.since.set(Some(Instant::now()));
        }
    }

    fn part(&self) -> f32 {
        self.since.get().map_or(0., |since| since.elapsed().as_secs_f32() / LASTS.as_secs_f32())
    }

    pub fn done(&self) -> bool {
        self.part() >= 1.
    }

    pub fn shown(&self) -> (f32, f32) {
        mix(self.part())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_page_stays_until_the_new_one_is_there() {
        assert_eq!((mix(0.), mix(1.)), ((1., 0.), (0., 1.)));
        assert_eq!(mix(LEAVES).0, 1.);
        assert_eq!(mix(COMES).1, 1.);
        for step in 0..=20 {
            let (old, new) = mix(step as f32 / 20.);
            assert!(1. - (1. - old) * (1. - new) > 0.8, "{step}: {old} {new}");
        }
    }

    #[test]
    fn it_starts_as_soon_as_the_new_page_is_ready() {
        let swap = Swap::new(4, WAITS_FOR_A_SEASON);
        swap.look(false);
        assert!(swap.waits() && !swap.done());
        assert_eq!(swap.shown(), (1., 0.));
        swap.look(true);
        assert!(!swap.waits() && !swap.done());
        let late = Swap::new(4, Duration::ZERO);
        late.look(false);
        assert!(!late.waits());
    }
}
