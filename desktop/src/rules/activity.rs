use std::collections::BTreeMap;

use crate::server::downloads::QueueState;

use super::downloads::{Row, Sections};
use super::storage::{SavePhase, Saving};

const DAY: i64 = 86_400_000;
const HOUR: i64 = 3_600_000;
const MINUTE: i64 = 60_000;
const DONE_SHOWS: i64 = 60_000;
const LEAST_SHARE: f64 = 0.04;
const UNKNOWN_SHARE: f64 = 0.25;
const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpeedUnit {
    #[default]
    Bits,
    Bytes,
}

impl SpeedUnit {
    pub fn from_setting(text: &str) -> Self {
        if text == "mbs" { Self::Bytes } else { Self::Bits }
    }
}

#[derive(Clone, Copy)]
pub struct Clock<'a> {
    pub now: i64,
    pub twelve_hours: bool,
    pub offset: &'a dyn Fn(i64) -> i64,
}

impl Clock<'_> {
    fn local(&self, at: i64) -> i64 {
        at.saturating_add((self.offset)(at))
    }

    fn hour(&self, hours: i64) -> (i64, &'static str) {
        match (self.twelve_hours, hours < 12) {
            (false, _) => (hours, ""),
            (true, true) => ((hours + 11) % 12 + 1, " AM"),
            (true, false) => ((hours + 11) % 12 + 1, " PM"),
        }
    }

    pub fn time(&self, at: i64) -> String {
        let past = self.local(at).rem_euclid(DAY);
        let (hour, half) = self.hour(past / HOUR);
        format!("{hour:02}:{:02}{half}", past / MINUTE % 60)
    }

    pub fn exact_time(&self, at: i64) -> String {
        let past = self.local(at).rem_euclid(DAY);
        let (hour, half) = self.hour(past / HOUR);
        let hour = if self.twelve_hours { hour.to_string() } else { format!("{hour:02}") };
        format!("{hour}:{:02}:{:02}{half}", past / MINUTE % 60, past / 1000 % 60)
    }

    pub fn relative(&self, unix: i64) -> String {
        let at = unix.saturating_mul(1000);
        let apart = at.saturating_sub(self.now);
        let far = apart.saturating_abs();
        let minutes = rounded(far as f64 / MINUTE as f64).max(1);
        let text = if minutes < 60 {
            format!("{minutes}m")
        } else if far < DAY {
            format!("{}h", rounded(minutes as f64 / 60.).min(23))
        } else {
            let days = self.local(at).div_euclid(DAY) - self.local(self.now).div_euclid(DAY);
            format!("{}d", days.abs().max(1))
        };
        if apart >= 0 { format!("in {text}") } else { format!("{text} ago") }
    }
}

pub(super) fn rounded(value: f64) -> i64 {
    (value + 0.5).floor() as i64
}

pub(super) fn fixed(value: f64, places: usize) -> String {
    let tie = (value * 8.).fract() == 0.;
    format!("{:.places$}", if tie { value + 1e-6 } else { value })
}

pub(super) fn trimmed(value: f64, places: usize) -> String {
    let text = fixed(value, places);
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_string() } else { text }
}

pub(super) fn joined(parts: impl IntoIterator<Item = String>, between: &str) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(between)
}

pub fn whole_numbers(words: &str) -> String {
    let mut all = String::with_capacity(words.len() + 8);
    for (at, letter) in words.char_indices() {
        let split = letter == ' ' && words[..at].ends_with(|before: char| before.is_ascii_digit());
        all.push(if split { '\u{a0}' } else { letter });
    }
    all
}

pub(super) fn when(on: bool, text: impl FnOnce() -> String) -> String {
    if on { text() } else { String::new() }
}

pub(super) fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let first = digits.len() % 3;
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && at % 3 == first {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub(super) fn size_of(bytes: f64) -> String {
    if !bytes.is_finite() || bytes < 1. {
        return "0 B".into();
    }
    let mut value = bytes;
    let mut unit = 0;
    while value >= 1024. && unit + 1 < UNITS.len() {
        value /= 1024.;
        unit += 1;
    }
    format!("{} {}", fixed(value, usize::from(unit > 0)), UNITS[unit])
}

pub fn size(bytes: i64) -> String {
    size_of(bytes as f64)
}

pub fn speed(mbps: f64, unit: SpeedUnit) -> String {
    if unit == SpeedUnit::Bits {
        return format!("{} Mbps", fixed(mbps, 1));
    }
    let each_second = mbps * 125_000.;
    let kilobytes = rounded(each_second / 1024.);
    if kilobytes < 1000 {
        return format!("{kilobytes} KB/s");
    }
    format!("{} MB/s", fixed(each_second / 1_048_576., 1))
}

pub fn speed_limit(bytes_each_second: i64, unit: SpeedUnit) -> String {
    let bytes = bytes_each_second as f64;
    match unit {
        SpeedUnit::Bytes => format!("{} MB/s", trimmed(bytes / 1_048_576., 1)),
        SpeedUnit::Bits => format!("{} Mbps", trimmed(bytes * 8. / 1_000_000., 1)),
    }
}

pub fn time_left(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0. {
        return String::new();
    }
    if seconds < 60. {
        return "under a minute left".into();
    }
    let minutes = rounded(seconds / 60.);
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("about {minutes} min left"),
        (hours, 0) => format!("about {hours} h left"),
        (hours, minutes) => format!("about {hours} h {minutes} min left"),
    }
}

pub fn place_word(place: usize) -> String {
    let end = match (place % 100, place % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{place}{end}")
}

pub fn episode_count(count: usize) -> String {
    if count == 1 { "1 episode".into() } else { format!("{count} episodes") }
}

pub fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Still {
    Waiting,
    Paused,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Activity {
    pub count: usize,
    pub progress: Option<f64>,
    pub trouble: usize,
    pub finished: usize,
    pub still: Option<Still>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub share: f64,
    pub spins: bool,
    pub trouble: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Nothing,
    Count(usize),
    Trouble,
    Done,
}

impl Activity {
    pub fn of_downloads(sections: &Sections) -> Self {
        let moving = || sections.active.iter().chain(&sections.held);
        let count = moving().count() + sections.searching.len() + sections.waiting.len();
        let quiet = count > 0 && sections.active.is_empty() && sections.searching.is_empty();
        let shares: Vec<f64> = moving()
            .filter(|row| row.total_bytes > 0)
            .map(|row| (row.bytes_on_disk as f64 / row.total_bytes as f64).min(1.))
            .collect();
        let stopped = |row: &Row| !row.waiting && row.wish_state() != Some(QueueState::Pending);
        let paused =
            sections.held.iter().all(stopped) && sections.waiting.iter().all(|wish| wish.state == QueueState::Paused);
        let progress =
            if shares.is_empty() { quiet.then_some(0.) } else { Some(shares.iter().sum::<f64>() / count as f64) };
        Self {
            count,
            progress,
            trouble: sections.failed.len(),
            finished: sections.finished.len(),
            still: quiet.then_some(if paused { Still::Paused } else { Still::Waiting }),
        }
    }

    pub fn of_saving(saving: &[Saving], finished: usize) -> Self {
        let going: Vec<f64> = saving
            .iter()
            .filter(|one| !matches!(one.phase, SavePhase::Failed | SavePhase::Paused))
            .map(Saving::share)
            .collect();
        Self {
            count: going.len(),
            progress: (!going.is_empty()).then(|| going.iter().sum::<f64>() / going.len() as f64),
            trouble: saving.iter().filter(|one| one.phase == SavePhase::Failed).count(),
            finished,
            still: None,
        }
    }

    pub fn join(self, other: Self) -> Self {
        let count = self.count + other.count;
        let weight = |one: Self| one.progress.unwrap_or(0.) * one.count as f64;
        let known = count > 0 && (self.progress.is_some() || other.progress.is_some());
        Self {
            count,
            progress: known.then(|| (weight(self) + weight(other)) / count as f64),
            trouble: self.trouble + other.trouble,
            finished: self.finished + other.finished,
            still: match (self.count, other.count) {
                (_, 0) => self.still,
                (0, _) => other.still,
                _ => None,
            },
        }
    }

    pub fn ring(&self) -> Option<Ring> {
        (self.count > 0).then(|| Ring {
            share: self.progress.unwrap_or(UNKNOWN_SHARE).clamp(LEAST_SHARE, 1.),
            spins: self.progress.is_none(),
            trouble: self.trouble > 0,
        })
    }

    pub fn mark(&self, done: bool) -> Mark {
        match (self.count, self.trouble, done) {
            (0, 0, true) => Mark::Done,
            (0, 0, false) => Mark::Nothing,
            (0, ..) => Mark::Trouble,
            (count, ..) => Mark::Count(count),
        }
    }

    pub fn idle(&self, done: bool) -> bool {
        self.mark(done) == Mark::Nothing
    }

    pub fn spoken(&self, done: bool) -> String {
        let how = match self.still {
            Some(Still::Waiting) => "waiting",
            Some(Still::Paused) => "paused",
            None => "in progress",
        };
        let parts = [
            when(self.count > 0, || format!("{} {how}", self.count)),
            when(self.trouble > 0, || format!("{} failed", self.trouble)),
            when(self.mark(done) == Mark::Done, || "all done".into()),
        ];
        joined(parts, ", ")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DoneFlash {
    count: usize,
    finished: usize,
    base: usize,
    open: bool,
    seen: bool,
    until: Option<i64>,
}

impl DoneFlash {
    pub fn see(&mut self, activity: &Activity, now: i64) -> bool {
        let Activity { count, finished, trouble, .. } = *activity;
        if !self.seen {
            *self = Self { count, finished, base: finished, open: count > 0, seen: true, until: None };
        }
        if self.count != count || self.finished != finished {
            let began = self.count == 0 && count > 0;
            let base = if began { finished } else { self.base.min(finished) };
            let over = self.open && count == 0 && trouble == 0 && finished > base;
            let removed = count == 0 && finished < self.finished;
            let until = if over { self.until.or(Some(now + DONE_SHOWS)) } else { self.until };
            let open = began || (self.open && !over && !removed);
            *self = Self { count, finished, base, open, seen: true, until: until.filter(|_| over || count == 0) };
        }
        self.until = self.until.filter(|until| now < *until);
        self.until.is_some()
    }
}

pub fn total_speed(rows: &[Row]) -> f64 {
    let mut fastest: BTreeMap<&str, f64> = BTreeMap::new();
    for row in rows {
        let best = fastest.entry(&row.info_hash).or_default();
        *best = best.max(row.mbps);
    }
    fastest.values().sum()
}

pub fn downloads_line(sections: &Sections, unit: SpeedUnit, paused: bool, done: bool) -> String {
    let mbps = total_speed(&sections.active);
    let line = Line {
        moving: sections.active.len() + sections.searching.len(),
        verb: "downloading",
        rate: when(mbps > 0., || speed(mbps, unit)),
        waiting: sections.held.len() + sections.waiting.len(),
        paused,
        trouble: sections.failed.len(),
    };
    line.words(done, "Nothing downloading")
}

pub fn saving_line(saving: &[Saving], unit: SpeedUnit, done: bool) -> String {
    let activity = Activity::of_saving(saving, 0);
    let bytes: f64 = saving.iter().filter(|one| one.phase == SavePhase::Saving).map(|one| one.rate).sum();
    let moving = saving.iter().filter(|one| matches!(one.phase, SavePhase::Saving | SavePhase::Preparing)).count();
    let line = Line {
        moving,
        verb: "saving",
        rate: when(bytes > 0., || speed(bytes * 8. / 1_000_000., unit)),
        waiting: activity.count.saturating_sub(moving),
        paused: false,
        trouble: activity.trouble,
    };
    line.words(done, "Nothing being saved")
}

pub fn page_heading(sections: &Sections) -> String {
    let line = Line {
        moving: sections.active.len() + sections.searching.len(),
        verb: "downloading",
        rate: String::new(),
        waiting: sections.held.len() + sections.waiting.len(),
        paused: false,
        trouble: sections.failed.len(),
    };
    line.words(false, "")
}

struct Line {
    moving: usize,
    verb: &'static str,
    rate: String,
    waiting: usize,
    paused: bool,
    trouble: usize,
}

impl Line {
    fn words(self, done: bool, nothing: &str) -> String {
        let Self { moving, verb, rate, waiting, paused, trouble } = self;
        let parts = [
            when(moving > 0, || format!("{moving} {verb}")),
            when(moving > 0, || rate),
            when(waiting > 0, || format!("{waiting} waiting")),
            when(waiting > 0 && paused, || "paused".into()),
            when(trouble > 0, || format!("{trouble} failed")),
        ];
        let words = joined(parts, " · ");
        if !words.is_empty() {
            return words;
        }
        if done { "All done".into() } else { nothing.into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UTC: Clock = Clock { now: 0, twelve_hours: false, offset: &|_| 0 };

    fn busy(count: usize, finished: usize) -> Activity {
        Activity { count, finished, ..Activity::default() }
    }

    #[test]
    fn a_number_keeps_its_unit_on_its_line() {
        assert_eq!(whole_numbers("24.4 Mbps · 24 peers"), "24.4\u{a0}Mbps · 24\u{a0}peers");
        assert_eq!(whole_numbers("Episode 7 is out"), "Episode 7\u{a0}is out");
    }

    #[test]
    fn sizes() {
        let cases =
            [(0, "0 B"), (-5, "0 B"), (1023, "1023 B"), (1024, "1.0 KB"), (1280, "1.3 KB"), (1 << 40, "1.0 TB")];
        for (bytes, text) in cases {
            assert_eq!(size(bytes), text);
        }
        assert_eq!(size((1 << 30) - 1), "1024.0 MB");
        assert_eq!(size(5 << 50), "5120.0 TB");
    }

    #[test]
    fn speeds() {
        assert_eq!(speed(48.25, SpeedUnit::Bits), "48.3 Mbps");
        assert_eq!(speed(1., SpeedUnit::Bytes), "122 KB/s");
        assert_eq!(speed(48.2, SpeedUnit::Bytes), "5.7 MB/s");
        assert_eq!(speed_limit(1_250_000, SpeedUnit::Bits), "10 Mbps");
        assert_eq!(speed_limit(1_572_864, SpeedUnit::Bytes), "1.5 MB/s");
    }

    #[test]
    fn times() {
        assert_eq!(time_left(f64::NAN), "");
        assert_eq!(time_left(59.), "under a minute left");
        assert_eq!(time_left(3600.), "about 1 h left");
        assert_eq!(time_left(3725.), "about 1 h 2 min left");
        assert_eq!(UTC.time(21 * HOUR + 40 * MINUTE), "21:40");
        let late = Clock { twelve_hours: true, offset: &|_| HOUR, ..UTC };
        assert_eq!(late.time(23 * HOUR), "12:00 AM");
        assert_eq!(late.exact_time(13 * HOUR + 1000), "2:00:01 PM");
        assert_eq!(UTC.relative(7200), "in 2h");
        assert_eq!(UTC.relative(-30), "1m ago");
        assert_eq!(late.time(i64::MAX), late.time(i64::MAX - HOUR));
    }

    #[test]
    fn places_and_counts() {
        let words: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 112, 122].map(place_word).into();
        assert_eq!(words, ["1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "112th", "122nd"]);
        assert_eq!(episode_count(1), "1 episode");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(grouped(123), "123");
    }

    #[test]
    fn the_done_flash_needs_a_finished_download() {
        let mut flash = DoneFlash::default();
        assert!(!flash.see(&busy(2, 5), 0));
        assert!(!flash.see(&busy(1, 6), 1000));
        assert!(flash.see(&busy(0, 7), 2000));
        assert!(flash.see(&busy(0, 7), 61_999));
        assert!(!flash.see(&busy(0, 7), 62_000));
        assert!(!flash.see(&busy(1, 7), 70_000));
        assert!(!flash.see(&busy(0, 6), 71_000));
        assert!(!flash.see(&busy(0, 7), 72_000));
    }

    #[test]
    fn the_ring_is_never_empty() {
        let ring = Activity { progress: Some(0.), ..busy(1, 0) }.ring();
        assert_eq!(ring, Some(Ring { share: 0.04, spins: false, trouble: false }));
        assert_eq!(busy(1, 0).ring().map(|ring| ring.spins), Some(true));
        assert_eq!(busy(0, 3).ring(), None);
    }

    #[test]
    fn two_lists_join_by_weight() {
        let here = Activity { progress: Some(0.5), still: Some(Still::Paused), ..busy(3, 1) };
        let there = Activity { progress: None, ..busy(1, 2) };
        let both = here.join(there);
        assert_eq!((both.count, both.progress, both.finished, both.still), (4, Some(0.375), 3, None));
        assert_eq!(here.join(Activity::default()).still, Some(Still::Paused));
    }
}
