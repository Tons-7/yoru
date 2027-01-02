use std::collections::HashSet;
use std::ops::Range;
use std::time::{Duration, Instant};

use crate::rules::schedule::Clock;
use crate::server::schedule::{Aired, Day};

const SLIPS: Duration = Duration::from_millis(260);

pub const ROW: f32 = 72.;
pub const HEAD: f32 = 44.;
const NOW: f32 = 28.;
const SAID: f32 = 60.;
const BETWEEN: f32 = 20.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Head,
    Fold { count: usize, open: bool },
    Now,
    Row { item: usize, first: bool },
    Done,
    Nothing,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub day: usize,
    pub what: What,
    pub top: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    pub all: Vec<Line>,
    pub height: f32,
}

pub type Key = (String, u8, i64, i64);

#[derive(Clone, Debug)]
pub struct Slip {
    fresh: Range<usize>,
    edge: f32,
    by: f32,
    since: Instant,
}

impl Slip {
    pub fn left(&self) -> f32 {
        (1. - self.since.elapsed().as_secs_f32() / SLIPS.as_secs_f32()).max(0.).powi(3)
    }

    pub fn moved(&self, at: usize, line: &Line, left: f32) -> (f32, f32) {
        if at < self.fresh.start {
            return (0., 1.);
        }
        if at >= self.fresh.end {
            return (-self.by * left, 1.);
        }
        let clear = (self.edge - self.by * left - line.top) / line.what.tall();
        (0., (clear * 3. - 2.).clamp(0., 1.))
    }

    pub fn reach(&self, left: f32) -> f32 {
        self.by * left
    }
}

impl What {
    pub fn tall(self) -> f32 {
        match self {
            Self::Head | Self::Fold { .. } => HEAD,
            Self::Now => NOW,
            Self::Row { .. } => ROW,
            Self::Done | Self::Nothing | Self::Failed => SAID,
        }
    }

    fn stops(self) -> bool {
        matches!(self, Self::Row { .. } | Self::Fold { .. })
    }
}

fn rows(items: &[Aired], from: usize, to: usize) -> impl Iterator<Item = What> {
    (from..to)
        .map(move |item| What::Row { item, first: item == from || items[item - 1].airing_at != items[item].airing_at })
}

pub fn worth_opening(day: &Day) -> bool {
    day.missing || !day.items.is_empty()
}

fn of_day(day: &Day, passed: bool, open: bool, now: i64) -> Vec<What> {
    if passed && !open {
        return Vec::new();
    }
    let count = day.items.len();
    let head = if passed { What::Fold { count, open } } else { What::Head };
    if count == 0 {
        return vec![head, if day.missing { What::Failed } else { What::Nothing }];
    }
    if passed {
        return std::iter::once(head).chain(rows(&day.items, 0, count)).collect();
    }
    let earlier = if day.today { day.items.partition_point(|item| item.airing_at <= now) } else { 0 };
    let mut all = vec![if earlier > 0 { What::Fold { count: earlier, open } } else { head }];
    all.extend(rows(&day.items, 0, if open { earlier } else { 0 }));
    if day.today {
        all.push(What::Now);
    }
    if earlier == count {
        all.push(What::Done);
    }
    all.extend(rows(&day.items, earlier, count));
    all
}

impl Lines {
    pub fn of(days: &[Day], open: &HashSet<String>, clock: &Clock) -> Self {
        Self::with(days, open, clock, |_| true)
    }

    pub fn of_own(days: &[Day], open: &HashSet<String>, clock: &Clock) -> Self {
        Self::with(days, open, clock, |day| day.today || worth_opening(day))
    }

    fn with(days: &[Day], open: &HashSet<String>, clock: &Clock, keep: impl Fn(&Day) -> bool) -> Self {
        let today = days.iter().position(|day| day.today).unwrap_or(0);
        let mut lines = Self::default();
        for (at, day) in days.iter().enumerate().filter(|(_, day)| keep(day)) {
            let own = of_day(day, at < today, open.contains(&day.date), clock.now());
            if !lines.all.is_empty() && !own.is_empty() {
                lines.height += BETWEEN;
            }
            for what in own {
                lines.all.push(Line { day: at, what, top: lines.height });
                lines.height += what.tall();
            }
        }
        lines
    }

    pub fn seen(&self, from: f32, to: f32) -> Range<usize> {
        let first = self.all.partition_point(|line| line.top + line.what.tall() < from);
        let last = self.all.partition_point(|line| line.top <= to);
        first..last.max(first)
    }

    pub fn slip(&self, day: usize, passed: bool, open: bool, by: f32) -> Slip {
        let first = self.all.partition_point(|line| line.day < day);
        let own = self.all[first..].iter().take_while(|line| line.day == day);
        let fresh = match (passed, open) {
            (true, _) => first..first + own.count(),
            (false, true) => first + 1..first + 1 + own.skip(1).take_while(|line| line.what != What::Now).count(),
            (false, false) => first + 1..first + 1,
        };
        let edge = self.all.get(fresh.end).map_or(self.height, |line| line.top);
        Slip { fresh, edge, by, since: Instant::now() }
    }

    pub fn day_top(&self, day: usize) -> Option<f32> {
        self.all.iter().find(|line| line.day == day).map(|line| line.top)
    }

    pub fn day_at(&self, top: f32) -> usize {
        let at = self.all.partition_point(|line| line.top <= top);
        self.all.get(at.saturating_sub(1)).map_or(0, |line| line.day)
    }

    pub fn first(&self) -> Option<usize> {
        self.all.iter().position(|line| matches!(line.what, What::Row { .. }))
    }

    pub fn step(&self, from: usize, key: &str, page: usize) -> Option<usize> {
        let stops: Vec<usize> = (0..self.all.len()).filter(|at| self.all[*at].what.stops()).collect();
        let last = stops.len().checked_sub(1)?;
        let now = stops.partition_point(|at| *at < from).min(last);
        let to = match key {
            "up" => now.checked_sub(1)?,
            "down" if stops[now] < from => now,
            "down" => (now + 1).min(last),
            "pageup" => now.saturating_sub(page.max(1)),
            "pagedown" => (now + page.max(1)).min(last),
            "home" => 0,
            "end" => last,
            _ => return None,
        };
        Some(stops[to])
    }

    pub fn key(&self, at: usize, days: &[Day]) -> Option<Key> {
        let line = self.all.get(at)?;
        let day = days.get(line.day)?;
        let (kind, id, episode) = match line.what {
            What::Row { item, .. } => {
                let item = day.items.get(item)?;
                (1, item.anime_id, item.episode)
            }
            What::Fold { .. } => (2, 0, 0),
            What::Now => (3, 0, 0),
            _ => (0, 0, 0),
        };
        Some((day.date.clone(), kind, id, episode))
    }

    pub fn find(&self, key: &Key, days: &[Day]) -> Option<usize> {
        (0..self.all.len()).find(|at| self.key(*at, days).as_ref() == Some(key))
    }

    pub fn moved_by(&self, before: &[(Key, f32)], days: &[Day]) -> f32 {
        let found = before.iter().find_map(|(key, top)| Some(self.all[self.find(key, days)?].top - top));
        found.unwrap_or(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW_AT: i64 = 1_798_545_600;

    fn clock() -> Clock {
        Clock { now_millis: NOW_AT * 1000, zone: jiff::tz::TimeZone::UTC, hour24: true }
    }

    fn day(date: &str, today: bool, hours: &[i64]) -> Day {
        let item = |(at, hour): (usize, &i64)| Aired {
            anime_id: at as i64 + 1,
            episode: 3,
            airing_at: NOW_AT + hour * 3600,
            ..Aired::default()
        };
        Day { date: date.into(), today, items: hours.iter().enumerate().map(item).collect(), ..Day::default() }
    }

    fn days() -> Vec<Day> {
        vec![
            day("2026-12-28", false, &[-30, -28]),
            day("2026-12-29", true, &[-2, 0, 1, 1, 4]),
            day("2026-12-30", false, &[]),
            Day { missing: true, ..day("2026-12-31", false, &[]) },
            day("2027-01-01", false, &[60]),
        ]
    }

    fn kinds(lines: &Lines, day: usize) -> Vec<What> {
        lines.all.iter().filter(|line| line.day == day).map(|line| line.what).collect()
    }

    #[test]
    fn what_has_passed_is_folded_and_today_stands_first() {
        let lines = Lines::of(&days(), &HashSet::new(), &clock());
        assert_eq!(kinds(&lines, 0), []);
        let row = |item, first| What::Row { item, first };
        let today = [What::Fold { count: 2, open: false }, What::Now];
        assert_eq!(kinds(&lines, 1), [&today[..], &[row(2, true), row(3, false), row(4, true)]].concat());
        assert_eq!(kinds(&lines, 2), [What::Head, What::Nothing]);
        assert_eq!(kinds(&lines, 3), [What::Head, What::Failed]);
        assert_eq!(kinds(&lines, 4), [What::Head, row(0, true)]);
        assert_eq!((lines.day_top(0), lines.day_top(1)), (None, Some(0.)));
        assert_eq!((lines.day_at(0.), lines.day_at(9e9)), (1, 4));
    }

    #[test]
    fn an_opened_day_shows_its_rows() {
        let open = HashSet::from(["2026-12-28".to_string(), "2026-12-29".to_string()]);
        let lines = Lines::of(&days(), &open, &clock());
        assert_eq!(kinds(&lines, 0).len(), 3);
        assert_eq!(kinds(&lines, 1).len(), 7);
        assert_eq!(kinds(&lines, 1)[3], What::Now);
        assert_eq!(lines.day_top(1), Some(HEAD + 2. * ROW + BETWEEN));
    }

    #[test]
    fn what_opens_comes_in_and_the_rest_makes_room() {
        let (past, today) = ("2026-12-28".to_string(), "2026-12-29".to_string());
        let lines =
            |open: &[&String]| Lines::of(&days(), &open.iter().map(|date| date.to_string()).collect(), &clock());
        let whole = lines(&[&today]);
        let slip = whole.slip(1, false, true, 2. * ROW);
        assert_eq!(slip.fresh, 1..3);
        let seen = |left| [0, 1, 2, 3].map(|at| slip.moved(at, &whole.all[at], left));
        assert_eq!(seen(1.), [(0., 1.), (0., 0.), (0., 0.), (-2. * ROW, 1.)]);
        assert_eq!(seen(0.5), [(0., 1.), (0., 1.), (0., 0.), (-ROW, 1.)]);
        assert_eq!(seen(0.), [(0., 1.); 4]);
        assert_eq!(lines(&[&past]).slip(0, true, true, 1.).fresh, 0..3);
        assert_eq!(lines(&[]).slip(0, true, false, 1.).fresh, 0..0);
        assert_eq!(lines(&[]).slip(1, false, false, 1.).fresh, 1..1);
    }

    #[test]
    fn an_empty_day_that_has_passed_shows_only_when_asked_for() {
        let days = [day("2026-12-28", false, &[]), day("2026-12-29", true, &[1])];
        let open = HashSet::from(["2026-12-28".to_string()]);
        let head = What::Fold { count: 0, open: true };
        assert_eq!(kinds(&Lines::of(&days, &HashSet::new(), &clock()), 0), []);
        assert_eq!(kinds(&Lines::of(&days, &open, &clock()), 0), [head, What::Nothing]);
        let failed = [Day { missing: true, ..days[0].clone() }, days[1].clone()];
        assert_eq!(kinds(&Lines::of(&failed, &open, &clock()), 0), [head, What::Failed]);
    }

    #[test]
    fn days_without_own_shows_are_left_out() {
        let days = [day("2026-12-29", true, &[]), day("2026-12-30", false, &[]), day("2026-12-31", false, &[60])];
        let own = Lines::of_own(&days, &HashSet::new(), &clock());
        assert_eq!(kinds(&own, 0), [What::Head, What::Nothing]);
        assert_eq!(kinds(&own, 1), []);
        assert_eq!(kinds(&own, 2), [What::Head, What::Row { item: 0, first: true }]);
        assert_eq!(own.day_top(2), Some(HEAD + SAID + BETWEEN));
        let failed = [days[0].clone(), Day { missing: true, ..days[1].clone() }];
        assert_eq!(kinds(&Lines::of_own(&failed, &HashSet::new(), &clock()), 1), [What::Head, What::Failed]);
        assert_eq!(kinds(&Lines::of(&days, &HashSet::new(), &clock()), 1), [What::Head, What::Nothing]);
    }

    #[test]
    fn a_day_that_is_over_says_so() {
        let lines = Lines::of(&[day("2026-12-29", true, &[-5, -1])], &HashSet::new(), &clock());
        assert_eq!(kinds(&lines, 0), [What::Fold { count: 2, open: false }, What::Now, What::Done]);
        assert_eq!(Lines::of(&[], &HashSet::new(), &clock()), Lines::default());
    }

    #[test]
    fn keys_step_over_rows_and_folds_only() {
        let lines = Lines::of(&days(), &HashSet::new(), &clock());
        let what = |at: usize| (lines.all[at].day, lines.all[at].what);
        let first = lines.first().unwrap();
        assert_eq!(what(first), (1, What::Row { item: 2, first: true }));
        let up = lines.step(first, "up", 5).unwrap();
        assert_eq!(what(up), (1, What::Fold { count: 2, open: false }));
        assert_eq!(lines.step(up, "up", 5), None);
        assert_eq!(lines.step(0, "end", 5).map(|at| what(at).0), Some(4));
        assert_eq!((lines.step(first, "x", 5), Lines::default().step(0, "down", 5)), (None, None));
    }

    #[test]
    fn the_place_is_kept_when_an_episode_comes_out_or_a_day_ends() {
        let before = Lines::of(&days(), &HashSet::new(), &clock());
        let all = days();
        let seen: Vec<(Key, f32)> = (3..7).filter_map(|at| Some((before.key(at, &all)?, before.all[at].top))).collect();
        let later = Clock { now_millis: (NOW_AT + 2 * 3600) * 1000, ..clock() };
        let after = Lines::of(&all, &HashSet::new(), &later);
        assert_eq!(after.moved_by(&seen, &all), -2. * ROW);
        assert_eq!(after.moved_by(&[], &all), 0.);
        assert_eq!(before.moved_by(&seen, &all), 0.);
    }
}
