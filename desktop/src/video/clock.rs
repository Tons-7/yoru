use std::sync::Mutex;
use std::time::{Duration, Instant};

const JUMP: f64 = 0.08;
const PULL: f64 = 0.05;
const UNWATCHED: Duration = Duration::from_secs(2);

struct Hand {
    from: f64,
    since: Option<Instant>,
    beat: Instant,
    speed: f64,
}

pub struct Clock(Mutex<Hand>);

impl Hand {
    fn at(&self, instant: Instant) -> f64 {
        let until = instant.min(self.beat + UNWATCHED);
        self.from + self.since.map_or(0., |since| until.saturating_duration_since(since).as_secs_f64()) * self.speed
    }

    fn beats(&mut self, instant: Instant) {
        if instant > self.beat + UNWATCHED {
            self.from = self.at(self.beat);
            self.since = self.since.map(|_| instant);
        }
        self.beat = instant;
    }

    fn follow(&mut self, heard: f64, speed: f64, instant: Instant) {
        if self.since.is_none() {
            return;
        }
        let now = self.at(instant);
        let off = heard - now;
        self.from = if off.abs() > JUMP * speed.max(1.) { heard } else { now + off * PULL };
        (self.since, self.beat) = (Some(instant), instant);
        self.speed = speed;
    }

    fn set_speed(&mut self, speed: f64, instant: Instant) {
        if speed != self.speed {
            self.beats(instant);
            self.from = self.at(instant);
            self.since = self.since.map(|_| instant);
            self.speed = speed;
        }
    }
}

impl Clock {
    pub fn new() -> Self {
        Self(Mutex::new(Hand { from: 0., since: None, beat: Instant::now(), speed: 1. }))
    }

    pub fn beat(&self) {
        self.0.lock().expect("clock").beats(Instant::now());
    }

    pub fn now(&self) -> f64 {
        self.0.lock().expect("clock").at(Instant::now())
    }

    pub fn running(&self) -> bool {
        self.0.lock().expect("clock").since.is_some()
    }

    pub fn run(&self, running: bool) {
        let mut hand = self.0.lock().expect("clock");
        if running != hand.since.is_some() {
            let instant = Instant::now();
            hand.beats(instant);
            hand.from = hand.at(instant);
            hand.since = running.then_some(instant);
        }
    }

    pub fn jump(&self, seconds: f64) {
        let mut hand = self.0.lock().expect("clock");
        (hand.from, hand.since) = (seconds, None);
    }

    pub fn follow(&self, heard: f64, speed: f64) {
        self.0.lock().expect("clock").follow(heard, speed, Instant::now());
    }

    pub fn set_speed(&self, speed: f64) {
        self.0.lock().expect("clock").set_speed(speed, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_night_asleep_is_not_played() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut hand = Hand { from: 780., since: Some(start), beat: start, speed: 1. };
        assert_eq!(hand.at(after(1)), 781.);
        assert_eq!(hand.at(after(30_000)), 782.);
        hand.beats(after(30_000));
        assert_eq!((hand.at(after(30_000)), hand.at(after(30_001))), (780., 781.));
    }

    #[test]
    fn a_stopped_clock_stands_still() {
        let clock = Clock::new();
        clock.jump(12.5);
        clock.follow(40., 1.);
        clock.set_speed(2.);
        assert_eq!(clock.now(), 12.5);
    }

    #[test]
    fn another_speed_goes_on_from_the_same_place() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut hand = Hand { from: 10., since: Some(start), beat: start, speed: 1. };
        hand.set_speed(2., after(1));
        assert!((hand.at(after(1)) - 11.).abs() < 1e-9 && (hand.at(after(3)) - 15.).abs() < 1e-9);
        hand.follow(15., 0.5, after(3));
        assert!((hand.at(after(5)) - 16.).abs() < 1e-9);
    }

    #[test]
    fn small_differences_are_smoothed_and_big_ones_taken() {
        let start = Instant::now();
        let mut hand = Hand { from: 10., since: Some(start), beat: start, speed: 1. };
        let later = start + Duration::from_secs(1);
        hand.follow(11.02, 1., later);
        assert!((hand.at(later) - 11.001).abs() < 1e-9);
        hand.follow(20., 1., later);
        assert_eq!(hand.at(later), 20.);
    }
}
