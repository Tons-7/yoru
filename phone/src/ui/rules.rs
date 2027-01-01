pub const JUMP: i64 = 10_000;
pub const STAYS: i64 = 3_500;

const NEAR: i64 = 1_500;
const PATIENCE: i64 = 8_000;
const SLOW: i64 = 500;
const QUICK: i64 = 250;
const RESTING: i64 = 500;
const END: i64 = 500;

pub fn clock(ms: i64) -> String {
    let total = ms.max(0) / 1000;
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

pub fn left(at: i64, length: i64) -> String {
    format!("-{}", clock((length / 1000 - at / 1000) * 1000))
}

pub fn part_at(x: f32, left: f32, width: f32) -> f32 {
    if width <= 0. { 0. } else { ((x - left) / width).clamp(0., 1.) }
}

pub fn part_of(at: i64, length: i64) -> f32 {
    if length <= 0 { 0. } else { (at as f64 / length as f64).clamp(0., 1.) as f32 }
}

pub fn over(playing: bool, at: i64, length: i64) -> bool {
    !playing && length > 0 && at >= length - END
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Sent {
    to: i64,
    until: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    held: Option<f32>,
    sent: Option<Sent>,
}

impl Place {
    pub fn holding(self) -> bool {
        self.held.is_some()
    }

    pub fn sought(self) -> bool {
        self.sent.is_some()
    }

    pub fn press(&mut self, part: f32) {
        self.held = Some(part);
    }

    pub fn drag(&mut self, part: f32) -> bool {
        let moved = self.held.is_some_and(|held| held != part);
        if moved {
            self.held = Some(part);
        }
        moved
    }

    pub fn give_up(&mut self) -> bool {
        self.held.take().is_some()
    }

    pub fn let_go(&mut self, length: i64, now: i64) -> Option<i64> {
        let part = self.held.take()?;
        (length > 0).then(|| self.send((f64::from(part) * length as f64).round() as i64, now))
    }

    pub fn jump(&mut self, by: i64, at: i64, length: i64, now: i64) -> i64 {
        let end = if length > 0 { length } else { i64::MAX };
        let from = self.sent.map_or(at, |sent| sent.to);
        self.send(from.saturating_add(by).clamp(0, end), now)
    }

    pub fn send(&mut self, to: i64, now: i64) -> i64 {
        self.sent = Some(Sent { to, until: now + PATIENCE });
        to
    }

    pub fn settle(&mut self, at: i64, now: i64) {
        if self.sent.is_some_and(|sent| now >= sent.until || (at - sent.to).abs() <= NEAR) {
            self.sent = None;
        }
    }

    pub fn shown(self, at: i64, length: i64) -> i64 {
        match (self.held, self.sent) {
            (Some(part), _) => (f64::from(part) * length.max(0) as f64).round() as i64,
            (None, Some(sent)) => sent.to,
            (None, None) => at,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    on: bool,
    until: i64,
}

impl Shown {
    pub fn new(now: i64) -> Self {
        Self { on: true, until: now + STAYS }
    }

    pub fn on(self) -> bool {
        self.on
    }

    pub fn show(&mut self, now: i64) {
        *self = Self::new(now);
    }

    pub fn tap(&mut self, now: i64) {
        if self.on {
            self.on = false;
        } else {
            self.show(now);
        }
    }

    pub fn pass(&mut self, stays: bool, now: i64) {
        if !self.on {
            return;
        }
        if stays {
            self.until = now + STAYS;
        } else if now >= self.until {
            self.on = false;
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wait {
    since: Option<i64>,
}

impl Wait {
    pub fn slow(&mut self, waiting: bool, now: i64) -> bool {
        if !waiting {
            self.since = None;
            return false;
        }
        now - *self.since.get_or_insert(now) >= SLOW
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub open: bool,
    pub playing: bool,
    pub slow: bool,
    pub second: i64,
    pub length: i64,
    pub late: u64,
    pub dropped: u64,
    pub title: String,
    pub trouble: Option<String>,
}

pub fn worth_drawing(shown: bool, before: &Seen, now: &Seen) -> bool {
    if shown {
        return before != now;
    }
    (before.open, before.slow, &before.trouble) != (now.open, now.slow, &now.trouble)
}

#[derive(Clone, Copy, Debug)]
pub struct Beat {
    pub shown: bool,
    pub playing: bool,
    pub waiting: bool,
    pub sought: bool,
    pub at: i64,
}

impl Beat {
    pub fn wait(self) -> u64 {
        let ms = match self {
            Self { shown: false, .. } => RESTING,
            Self { playing: true, waiting: false, sought: false, .. } => 1000 - self.at.rem_euclid(1000) + 10,
            _ => QUICK,
        };
        ms as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Down,
    Move,
    Up,
    Lost,
}

#[derive(Debug, Default)]
pub struct Fingers {
    count: u64,
    held: Vec<(i32, u64)>,
}

impl Fingers {
    pub fn turn(&mut self, action: i32, pointer: i32) -> Vec<(u64, Step)> {
        let place = self.held.iter().position(|(held, _)| *held == pointer);
        match (action, place) {
            (0, _) => {
                let lost = place.map(|place| (self.held.remove(place).1, Step::Lost));
                self.count += 1;
                self.held.push((pointer, self.count));
                lost.into_iter().chain([(self.count, Step::Down)]).collect()
            }
            (1, Some(place)) => vec![(self.held[place].1, Step::Move)],
            (2, Some(place)) => vec![(self.held.remove(place).1, Step::Up)],
            (3, _) => self.held.drain(..).map(|(_, id)| (id, Step::Lost)).collect(),
            _ => Vec::new(),
        }
    }
}

type Spot = (f32, f32);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pinched {
    pub stage: Step,
    pub by: f32,
    pub at: Spot,
}

#[derive(Debug, Default)]
pub struct Pinch {
    held: Vec<(u64, Spot)>,
    wide: Option<f32>,
}

impl Pinch {
    pub fn on(&self) -> bool {
        self.held.len() > 1
    }

    fn spread(&self) -> Option<(f32, Spot)> {
        let [(_, one), (_, two), ..] = self.held[..] else { return None };
        let wide = (one.0 - two.0).hypot(one.1 - two.1).max(1.);
        Some((wide, ((one.0 + two.0) / 2., (one.1 + two.1) / 2.)))
    }

    pub fn turn(&mut self, id: u64, step: Step, at: Spot) -> Option<Pinched> {
        let place = self.held.iter().position(|(held, _)| *held == id);
        match (step, place) {
            (Step::Down, _) => {
                self.held.push((id, at));
                let (wide, at) = self.spread().filter(|_| self.held.len() == 2)?;
                self.wide = Some(wide);
                Some(Pinched { stage: Step::Down, by: 0., at })
            }
            (Step::Move, Some(place)) => {
                self.held[place].1 = at;
                let before = self.wide.filter(|_| place < 2)?;
                let (wide, at) = self.spread()?;
                self.wide = Some(wide);
                Some(Pinched { stage: Step::Move, by: wide / before - 1., at })
            }
            (Step::Up | Step::Lost, Some(place)) => {
                let (_, last) = self.held.remove(place);
                self.wide.take_if(|_| place < 2).map(|_| Pinched { stage: step, by: 0., at: last })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: i64 = 24 * 60 * 1000;

    #[test]
    fn times_are_short_and_never_below_nothing() {
        assert_eq!([0, 999, 65_000, 3_600_000, -5].map(clock), ["0:00", "0:00", "1:05", "1:00:00", "0:00"]);
        assert_eq!(left(60_000, 125_000), "-1:05");
        assert_eq!(left(130_000, 125_000), "-0:00");
    }

    #[test]
    fn the_time_gone_and_the_time_left_add_up() {
        assert_eq!((clock(39_400), left(39_400, 40_020)), ("0:39".into(), "-0:01".into()));
        assert_eq!(left(600, LENGTH), "-24:00");
    }

    #[test]
    fn a_touch_on_the_bar_finds_its_place() {
        assert_eq!([150., 50., 900.].map(|x| part_at(x, 100., 200.)), [0.25, 0., 1.]);
        assert_eq!(part_at(10., 0., 0.), 0.);
        assert_eq!((part_of(LENGTH / 4, LENGTH), part_of(5, 0), part_of(LENGTH * 2, LENGTH)), (0.25, 0., 1.));
    }

    #[test]
    fn a_drag_shows_its_place_and_seeks_once_on_release() {
        let mut place = Place::default();
        assert!(!place.drag(0.9));
        place.press(0.25);
        assert!(place.holding() && place.drag(0.5) && !place.drag(0.5));
        assert_eq!(place.shown(1_000, LENGTH), LENGTH / 2);
        assert_eq!(place.let_go(LENGTH, 0), Some(LENGTH / 2));
        assert_eq!(place.let_go(LENGTH, 0), None);
    }

    #[test]
    fn the_bar_waits_at_the_new_place_until_the_film_is_there() {
        let mut place = Place::default();
        place.press(0.5);
        place.let_go(LENGTH, 0);
        place.settle(1_000, 100);
        assert_eq!(place.shown(1_000, LENGTH), LENGTH / 2);
        place.settle(LENGTH / 2 + 900, 200);
        assert!(!place.sought());
        assert_eq!(place.shown(LENGTH / 2 + 9_000, LENGTH), LENGTH / 2 + 9_000);
    }

    #[test]
    fn a_seek_that_never_lands_is_forgotten() {
        let mut place = Place::default();
        place.jump(JUMP, 0, LENGTH, 0);
        place.settle(0, PATIENCE - 1);
        assert!(place.sought());
        place.settle(0, PATIENCE);
        assert_eq!(place.shown(0, LENGTH), 0);
    }

    #[test]
    fn a_lost_drag_seeks_nowhere() {
        let mut place = Place::default();
        place.press(0.5);
        assert!(place.give_up() && !place.give_up());
        assert_eq!((place.shown(7, LENGTH), place.let_go(LENGTH, 0)), (7, None));
    }

    #[test]
    fn a_film_without_a_length_cannot_be_dragged() {
        let mut place = Place::default();
        place.press(0.5);
        assert_eq!((place.shown(7, 0), place.let_go(0, 0)), (0, None));
    }

    #[test]
    fn quick_jumps_add_up_and_stay_inside() {
        let mut place = Place::default();
        assert_eq!([0, 50, 90].map(|now| place.jump(JUMP, 1_000, LENGTH, now)), [11_000, 21_000, 31_000]);
        assert_eq!(Place::default().jump(-JUMP, 4_000, LENGTH, 0), 0);
        assert_eq!(Place::default().jump(JUMP, LENGTH - 5, LENGTH, 0), LENGTH);
        assert_eq!(Place::default().jump(JUMP, 5, 0, 0), JUMP + 5);
    }

    #[test]
    fn a_tap_shows_and_hides() {
        let mut shown = Shown::new(0);
        shown.tap(10);
        assert!(!shown.on());
        shown.pass(true, 20);
        assert!(!shown.on());
        shown.tap(30);
        assert!(shown.on());
    }

    #[test]
    fn controls_leave_by_themselves_only_when_nothing_holds_them() {
        let mut shown = Shown::new(0);
        shown.pass(false, STAYS - 1);
        assert!(shown.on());
        shown.pass(true, STAYS + 5);
        shown.pass(false, STAYS + 10);
        assert!(shown.on());
        shown.pass(false, STAYS * 2 + 5);
        assert!(!shown.on());
    }

    #[test]
    fn only_a_long_wait_is_shown() {
        let mut wait = Wait::default();
        assert!(!wait.slow(true, 1_000) && !wait.slow(true, 1_400) && wait.slow(true, 1_500));
        assert!(!wait.slow(false, 1_600) && !wait.slow(true, 1_700));
    }

    #[test]
    fn hidden_controls_draw_nothing_while_time_passes() {
        let before = Seen { open: true, playing: true, ..Seen::default() };
        let later = Seen { second: 9, late: 3, ..before.clone() };
        let broken = Seen { trouble: Some("No sound".into()), ..before.clone() };
        assert!(!worth_drawing(false, &before, &later) && worth_drawing(true, &before, &later));
        assert!(worth_drawing(false, &before, &broken) && !worth_drawing(true, &before, &before));
    }

    #[test]
    fn the_next_look_is_when_the_second_turns() {
        let beat = Beat { shown: true, playing: true, waiting: false, sought: false, at: 61_300 };
        assert_eq!(beat.wait(), 710);
        assert_eq!(Beat { sought: true, ..beat }.wait(), QUICK as u64);
        assert_eq!(Beat { shown: false, ..beat }.wait(), RESTING as u64);
    }

    #[test]
    fn the_end_is_only_the_end_when_it_stopped() {
        assert!(over(false, LENGTH, LENGTH) && !over(true, LENGTH, LENGTH));
        assert!(!over(false, 0, 0) && !over(false, LENGTH / 2, LENGTH));
    }

    #[test]
    fn a_finger_keeps_its_number_until_it_leaves() {
        let mut fingers = Fingers::default();
        assert_eq!(fingers.turn(0, 0), [(1, Step::Down)]);
        assert_eq!(fingers.turn(0, 1), [(2, Step::Down)]);
        assert_eq!(fingers.turn(1, 0), [(1, Step::Move)]);
        assert_eq!(fingers.turn(2, 0), [(1, Step::Up)]);
        assert_eq!(fingers.turn(0, 0), [(3, Step::Down)]);
    }

    #[test]
    fn a_taken_touch_loses_every_finger() {
        let mut fingers = Fingers::default();
        fingers.turn(0, 0);
        fingers.turn(0, 1);
        assert_eq!(fingers.turn(3, 0), [(1, Step::Lost), (2, Step::Lost)]);
        assert!(fingers.turn(1, 0).is_empty() && fingers.turn(2, 1).is_empty() && fingers.turn(9, 1).is_empty());
    }

    #[test]
    fn two_fingers_pinch_until_one_of_them_leaves() {
        let mut pinch = Pinch::default();
        assert_eq!(pinch.turn(1, Step::Down, (0., 0.)), None);
        assert_eq!(pinch.turn(1, Step::Move, (10., 0.)), None);
        assert!(!pinch.on());
        let pinched = |stage, by, at| Some(Pinched { stage, by, at });
        assert_eq!(pinch.turn(2, Step::Down, (110., 0.)), pinched(Step::Down, 0., (60., 0.)));
        assert!(pinch.on());
        assert_eq!(pinch.turn(2, Step::Move, (160., 0.)), pinched(Step::Move, 0.5, (85., 0.)));
        assert_eq!(pinch.turn(3, Step::Down, (0., 90.)), None);
        assert_eq!(pinch.turn(3, Step::Move, (0., 99.)), None);
        assert_eq!(pinch.turn(1, Step::Up, (10., 0.)), pinched(Step::Up, 0., (10., 0.)));
        assert_eq!(pinch.turn(2, Step::Move, (90., 0.)), None);
        assert_eq!(pinch.turn(3, Step::Lost, (0., 0.)), None);
        assert_eq!((pinch.turn(2, Step::Up, (0., 0.)), pinch.on()), (None, false));
    }

    #[test]
    fn a_finger_that_never_left_is_let_go_before_it_lands_again() {
        let mut fingers = Fingers::default();
        fingers.turn(0, 0);
        assert_eq!(fingers.turn(0, 0), [(1, Step::Lost), (2, Step::Down)]);
    }
}
