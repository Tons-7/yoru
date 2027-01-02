use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;

use super::gpu::{self, Gpu};
pub use super::sharp::{Level, Mode};
use super::sharp::{Plan, Sharp, plan};

const SMALLEST: u32 = 64;
const MOST_SHARE: f64 = 0.5;
const PLAIN_GAP: Duration = Duration::from_millis(42);
const LONGEST_GAP: Duration = Duration::from_millis(250);
const GAPS: usize = 24;
const ENOUGH_GAPS: usize = 8;
const TIGHT_FOR: Duration = Duration::from_secs(4);
const BEHIND_FOR: Duration = Duration::from_secs(1);
const CLIMB_FIRST: Duration = Duration::from_secs(5 * 60);
const CLIMB_MOST: Duration = Duration::from_secs(2 * 60 * 60);
const CLIMB_FAILED: Duration = Duration::from_secs(60);

type Size = (u32, u32);
pub type View = (gpu::View, Size);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wish {
    pub on: bool,
    pub mode: Mode,
    pub level: Option<Level>,
}

impl Default for Wish {
    fn default() -> Self {
        Self { on: false, mode: Mode::A, level: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Off,
    Starting,
    On,
    Bright,
    Slow,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub stage: Stage,
    pub level: Option<Level>,
    pub cost: Option<Duration>,
}

static LEARNED: Mutex<Option<Auto>> = Mutex::new(None);

#[derive(Clone, Copy)]
struct Auto {
    level: Option<Level>,
    since: Instant,
    wait: Duration,
    climbed: Option<Instant>,
}

struct Building {
    plan: Plan,
    source: Size,
    done: Receiver<Result<Sharp>>,
}

pub struct Sharper {
    wish: Wish,
    auto: Auto,
    sharp: Option<(Size, Sharp)>,
    building: Option<Building>,
    failed: Option<String>,
    bright: bool,
    gaps: Vec<Duration>,
    next_gap: usize,
    last: Option<Instant>,
    slow_since: Option<Instant>,
    asked: u32,
    held: Option<View>,
    wished: bool,
    lasts: Option<&'static Mutex<Option<Auto>>>,
}

impl Level {
    fn lower(self) -> Option<Self> {
        match self {
            Self::Full => Some(Self::Balanced),
            Self::Balanced => Some(Self::Light),
            Self::Light => None,
        }
    }
}

fn higher(level: Option<Level>) -> Level {
    match level {
        None => Level::Light,
        Some(Level::Light) => Level::Balanced,
        Some(_) => Level::Full,
    }
}

impl Auto {
    fn new(now: Instant) -> Self {
        Self { level: Some(Level::Full), since: now, wait: CLIMB_FIRST, climbed: None }
    }

    fn down(&mut self, now: Instant) {
        if self.climbed.take().is_some_and(|climbed| now - climbed < CLIMB_FAILED) {
            self.wait = (self.wait * 2).min(CLIMB_MOST);
        }
        (self.level, self.since) = (self.level.and_then(Level::lower), now);
    }

    fn climb(&mut self, now: Instant) -> bool {
        let up = self.level != Some(Level::Full) && now - self.since >= self.wait;
        if up {
            (self.level, self.since, self.climbed) = (Some(higher(self.level)), now, Some(now));
        }
        up
    }
}

fn middle(times: &[Duration]) -> Option<Duration> {
    let mut times = times.to_vec();
    times.sort();
    times.get(times.len() / 2).copied()
}

fn is_slow(cost: Duration, gap: Duration) -> bool {
    cost.as_secs_f64() > gap.as_secs_f64() * MOST_SHARE
}

fn stays_slow(since: &mut Option<Instant>, cost: Option<Duration>, gap: Duration, now: Instant) -> bool {
    let Some(cost) = cost.filter(|cost| is_slow(*cost, gap)) else {
        *since = None;
        return false;
    };
    let patience = if cost > gap { BEHIND_FOR } else { TIGHT_FOR };
    now - *since.get_or_insert(now) >= patience
}

impl Sharper {
    pub fn new() -> Self {
        Self {
            wish: Wish::default(),
            auto: Auto::new(Instant::now()),
            sharp: None,
            building: None,
            failed: None,
            bright: false,
            gaps: Vec::new(),
            next_gap: 0,
            last: None,
            slow_since: None,
            asked: 0,
            held: None,
            wished: false,
            lasts: None,
        }
    }

    pub fn lasting() -> Self {
        Self::learning(&LEARNED)
    }

    fn learning(lasts: &'static Mutex<Option<Auto>>) -> Self {
        let new = Self::new();
        let known = *lasts.lock().unwrap_or_else(PoisonError::into_inner);
        let auto = known.map_or(new.auto, |auto| Auto { since: Instant::now(), ..auto });
        Self { auto, lasts: Some(lasts), ..new }
    }

    fn learn(&self) {
        if let Some(lasts) = self.lasts {
            *lasts.lock().unwrap_or_else(PoisonError::into_inner) = Some(self.auto);
        }
    }

    fn step_down(&mut self, now: Instant) {
        self.auto.down(now);
        self.learn();
    }

    pub fn level(&self) -> Option<Level> {
        if self.wish.on { self.wish.level.or(self.auto.level) } else { None }
    }

    pub fn can_lower(&self) -> bool {
        self.wish.level.is_none() && self.level().is_some() && self.failed.is_none() && !self.bright
    }

    pub fn status(&self) -> Status {
        let stage = match (&self.failed, self.level()) {
            _ if !self.wish.on => Stage::Off,
            (Some(why), _) => Stage::Failed(why.clone()),
            (_, None) => Stage::Slow,
            _ if self.bright => Stage::Bright,
            _ if self.sharp.is_none() => Stage::Starting,
            _ => Stage::On,
        };
        let cost = self.sharp.as_ref().filter(|_| stage == Stage::On).and_then(|(_, sharp)| sharp.cost());
        Status { level: self.level().filter(|_| stage == Stage::On), stage, cost }
    }

    pub fn set_wish(&mut self, wish: Wish) -> bool {
        if self.wish == wish {
            return false;
        }
        if !self.wish.on || (self.wish.mode, self.wish.level) != (wish.mode, wish.level) {
            self.failed = None;
        }
        let again = self.wish.level.is_some() || (!self.wish.on && self.auto.level.is_none());
        if std::mem::replace(&mut self.wished, true) && again && wish.on && wish.level.is_none() {
            self.auto = Auto::new(Instant::now());
            self.learn();
        }
        self.wish = wish;
        self.rest();
        true
    }

    fn rest(&mut self) {
        self.gaps.clear();
        (self.next_gap, self.last, self.slow_since) = (0, None, None);
        if self.level().is_none() || self.failed.is_some() {
            (self.sharp, self.building, self.held) = (None, None, None);
        }
    }

    pub fn lower(&mut self, asked: u32) -> bool {
        let wanted = asked > self.asked;
        self.asked = asked;
        if !wanted || !self.can_lower() {
            return false;
        }
        self.step_down(Instant::now());
        self.rest();
        true
    }

    fn pace(&mut self, now: Instant) {
        let Some(gap) = self.last.replace(now).map(|last| now - last).filter(|gap| *gap < LONGEST_GAP) else {
            return;
        };
        if self.gaps.len() < GAPS {
            self.gaps.push(gap);
        } else {
            self.gaps[self.next_gap] = gap;
        }
        self.next_gap = (self.next_gap + 1) % GAPS;
    }

    fn judge(&mut self, now: Instant) {
        if self.wish.level.is_some() {
            return;
        }
        let cost = self.sharp.as_ref().filter(|_| self.building.is_none()).and_then(|(_, sharp)| sharp.cost());
        let gap = middle(&self.gaps).filter(|_| self.gaps.len() >= ENOUGH_GAPS).unwrap_or(PLAIN_GAP);
        let slow = stays_slow(&mut self.slow_since, cost, gap, now);
        if slow {
            self.step_down(now);
        }
        if slow || self.auto.climb(now) {
            self.learn();
            self.rest();
        }
    }

    fn collect(&mut self) {
        let Some(building) = &self.building else { return };
        let done = match building.done.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("it stopped while starting")),
        };
        let source = building.source;
        self.building = None;
        match done {
            Ok(sharp) => self.sharp = Some((source, sharp)),
            Err(error) => self.fail(&error),
        }
    }

    fn fail(&mut self, error: &anyhow::Error) {
        (self.sharp, self.building, self.held) = (None, None, None);
        if self.wish.level.is_none() && self.auto.level.and_then(Level::lower).is_some() {
            eprintln!("trying a lighter sharper picture: {error:#}");
            self.step_down(Instant::now());
        } else {
            self.failed = Some(format!("{error:#}"));
        }
        self.rest();
    }

    fn build(&mut self, gpu: &Gpu, level: Level, source: Size, shown: Size) {
        let (mode, wanted) = (self.wish.mode, plan(self.wish.mode, level, source, shown));
        let ready = self.sharp.as_ref().is_some_and(|(from, sharp)| *from == source && sharp.fits(&wanted));
        if ready || self.building.as_ref().is_some_and(|other| other.plan == wanted && other.source == source) {
            return;
        }
        if self.building.is_some() {
            return;
        }
        let gpu = gpu.clone();
        let (tell, done) = channel();
        let started = std::thread::Builder::new().name("sharper picture".into()).spawn(move || {
            let _ = tell.send(Sharp::new(&gpu, mode, level, source, shown));
        });
        match started {
            Ok(_) => self.building = Some(Building { plan: wanted, source, done }),
            Err(error) => self.fail(&error.into()),
        }
    }

    pub fn arrived(&mut self) -> bool {
        let waited = self.building.is_some();
        self.collect();
        waited && self.building.is_none()
    }

    pub fn run(&mut self, gpu: &Gpu, input: (&gpu::View, Size), shown: Size) {
        let now = Instant::now();
        (self.held, self.bright) = (None, false);
        self.pace(now);
        self.collect();
        self.judge(now);
        let Some(level) = self.level().filter(|_| self.failed.is_none()) else { return };
        let (view, source) = input;
        if source.0.min(source.1) < SMALLEST || shown.0.min(shown.1) < SMALLEST {
            return;
        }
        self.build(gpu, level, source, shown);
        let Some((_, sharp)) = self.sharp.as_mut().filter(|(from, _)| *from == source) else { return };
        match sharp.run(gpu, view) {
            Ok(made) => self.held = Some((made, sharp.size())),
            Err(error) => self.fail(&error),
        }
    }

    pub fn skip(&mut self, bright: bool) {
        (self.held, self.bright) = (None, bright);
    }

    pub fn made(&self) -> Option<&View> {
        self.held.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(level: Option<Level>) -> Sharper {
        let mut sharper = Sharper::new();
        sharper.set_wish(Wish { on: true, mode: Mode::A, level });
        sharper
    }

    #[test]
    fn the_next_episode_starts_with_the_level_that_kept_up() {
        static KEPT: Mutex<Option<Auto>> = Mutex::new(None);
        let automatic = Wish { on: true, mode: Mode::A, level: None };
        let mut first = Sharper::learning(&KEPT);
        first.set_wish(automatic);
        assert!(first.level() == Some(Level::Full) && first.lower(1));
        let mut next = Sharper::learning(&KEPT);
        next.set_wish(automatic);
        assert_eq!(next.level(), Some(Level::Balanced));
        next.set_wish(Wish { level: Some(Level::Light), ..automatic });
        next.set_wish(automatic);
        assert_eq!((next.level(), Sharper::learning(&KEPT).auto.level), (Some(Level::Full), Some(Level::Full)));
    }

    #[test]
    fn automatic_steps_down_one_at_a_time_and_then_rests() {
        let mut sharper = on(None);
        let mut levels = Vec::new();
        for asked in 1..=4 {
            levels.push(sharper.level());
            sharper.lower(asked);
        }
        assert_eq!(levels, [Some(Level::Full), Some(Level::Balanced), Some(Level::Light), None]);
        assert_eq!(sharper.status().stage, Stage::Slow);
        assert!(!sharper.can_lower());
    }

    #[test]
    fn a_picked_level_is_never_changed() {
        let mut sharper = on(Some(Level::Full));
        assert!(!sharper.lower(1) && !sharper.can_lower());
        assert_eq!(sharper.level(), Some(Level::Full));
    }

    #[test]
    fn being_asked_once_steps_down_once() {
        let mut sharper = on(None);
        assert!(sharper.lower(1) && !sharper.lower(1));
        assert_eq!(sharper.level(), Some(Level::Balanced));
    }

    #[test]
    fn automatic_climbs_back_and_waits_longer_after_a_fall() {
        let start = Instant::now();
        let mut auto = Auto::new(start);
        assert!(!auto.climb(start + CLIMB_MOST));
        auto.down(start);
        assert!(!auto.climb(start + CLIMB_FIRST / 2));
        let up = start + CLIMB_FIRST;
        assert!(auto.climb(up) && auto.level == Some(Level::Full));
        auto.down(up + CLIMB_FAILED / 2);
        assert_eq!((auto.level, auto.wait), (Some(Level::Balanced), CLIMB_FIRST * 2));
        let again = up + CLIMB_FAILED / 2 + CLIMB_FIRST * 2;
        assert!(auto.climb(again));
        auto.down(again + CLIMB_FAILED * 2);
        assert_eq!(auto.wait, CLIMB_FIRST * 2);
    }

    #[test]
    fn half_of_the_time_between_two_pictures_is_the_limit() {
        let ms = Duration::from_millis;
        assert!(!is_slow(ms(17), ms(42)) && is_slow(ms(31), ms(42)) && is_slow(ms(6), ms(8)));
        assert_eq!(middle(&[ms(9), ms(1), ms(5)]), Some(ms(5)));
        assert_eq!(middle(&[]), None);
    }

    #[test]
    fn a_slow_start_alone_steps_nothing_down() {
        let ms = Duration::from_millis;
        let (start, gap, mut since) = (Instant::now(), ms(42), None);
        let mut slow = |cost: u64, at: u64| stays_slow(&mut since, Some(ms(cost)), gap, start + ms(at));
        assert!(!slow(30, 0) && !slow(30, 3900) && !slow(7, 3950));
        assert!(!slow(30, 4000) && !slow(30, 7900) && slow(30, 8000));
        assert!(!slow(7, 8100) && !slow(60, 9000) && !slow(60, 9900) && slow(60, 10000));
        assert!(!stays_slow(&mut since, None, gap, start + ms(20000)) && since.is_none());
    }

    #[test]
    fn a_level_that_cannot_run_makes_room_for_a_lighter_one() {
        let why = anyhow::anyhow!("no memory");
        let mut sharper = on(None);
        sharper.fail(&why);
        assert_eq!((sharper.level(), sharper.status().stage), (Some(Level::Balanced), Stage::Starting));
        sharper.fail(&why);
        sharper.fail(&why);
        assert_eq!(sharper.status().stage, Stage::Failed("no memory".into()));
        sharper.set_wish(Wish { on: true, mode: Mode::A, level: Some(Level::Light) });
        assert_eq!(sharper.status().stage, Stage::Starting);
        sharper.skip(true);
        assert_eq!(sharper.status().stage, Stage::Bright);
    }

    #[test]
    fn switched_off_it_holds_nothing() {
        let mut sharper = on(None);
        sharper.failed = Some("no".into());
        assert_eq!(sharper.status().stage, Stage::Failed("no".into()));
        assert!(sharper.set_wish(Wish::default()));
        assert_eq!(sharper.status(), Status::default());
        assert!(sharper.set_wish(Wish { on: true, ..Wish::default() }));
        assert_eq!(sharper.status().stage, Stage::Starting);
    }
}
