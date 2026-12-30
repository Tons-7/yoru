use std::collections::HashSet;
use std::time::Duration;

use crate::server::episodes::{Skip, SkipMarked, Skips};
use crate::server::settings::Prefs;

const JUMP_TAIL: f64 = 0.4;
const BUTTON_TAIL: f64 = 0.5;
const SEEK_SLACK: f64 = 0.5;
const SHOWN_FOR: i64 = 5000;
const GUARD: i64 = 500;
const THINNEST: f64 = 0.004;
const ASK_SOON: Duration = Duration::from_secs(5);
const ASK_LATER: Duration = Duration::from_secs(60);

pub const SAVING: &str = "Saving…";
pub const FORGOTTEN: &str = "Marks forgotten";
pub const HOST_DECIDES: &str = "The host decides in this room";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Off,
    #[default]
    Button,
    Auto,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Off, Self::Button, Self::Auto];

    pub fn read(word: &str) -> Self {
        match word {
            "auto" | "true" => Self::Auto,
            "off" => Self::Off,
            _ => Self::Button,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Button => "button",
            Self::Auto => "auto",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Button => "Button",
            Self::Auto => "Auto",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    Opening,
    Ending,
    Recap,
    Preview,
    Eyecatch,
    Chapter,
}

impl Part {
    pub fn of(kind: &str) -> Option<Self> {
        Some(match kind.to_lowercase().as_str() {
            "op" | "mixed-op" => Self::Opening,
            "ed" | "mixed-ed" => Self::Ending,
            "recap" => Self::Recap,
            "preview" => Self::Preview,
            "eyecatch" => Self::Eyecatch,
            "skip" => Self::Chapter,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Opening => "Opening",
            Self::Ending => "Ending",
            Self::Recap => "Recap",
            Self::Preview => "Preview",
            Self::Eyecatch => "Eyecatch",
            Self::Chapter => "Chapter",
        }
    }
}

pub fn part_name(kind: &str) -> String {
    Part::of(kind).map_or_else(|| kind.to_string(), |part| part.name().to_string())
}

fn inside(kind: &str) -> String {
    Part::of(kind).map_or_else(|| "ahead".to_string(), |part| part.name().to_lowercase())
}

pub fn button_words(skip: &Skip) -> String {
    format!("Skip {}", inside(&skip.kind))
}

pub fn skipped_words(skip: &Skip) -> String {
    format!("Skipped {}", inside(&skip.kind))
}

pub fn source_words(source: &str) -> &str {
    match source {
        "marked" => "Yours",
        "chapters" => "Chapters",
        "aniskip" => "AniSkip",
        "found" => "Found by Yoru",
        other => other,
    }
}

pub fn none_words(finding: bool) -> &'static str {
    if finding { "Looking for the opening and ending…" } else { "None known for this episode." }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Auto {
    pub opening: bool,
    pub ending: bool,
    pub recap: bool,
    pub preview: bool,
    pub chapter: bool,
}

impl Auto {
    fn takes(self, kind: &str) -> bool {
        match Part::of(kind) {
            Some(Part::Opening) => self.opening,
            Some(Part::Ending) => self.ending,
            Some(Part::Recap) => self.recap,
            Some(Part::Preview | Part::Eyecatch) => self.preview,
            Some(Part::Chapter) => self.chapter,
            None => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub opening: Mode,
    pub ending: Mode,
    pub recap: bool,
    pub preview: bool,
    pub keep_first_and_last: bool,
}

impl Choice {
    pub fn read(prefs: &Prefs) -> Self {
        Self {
            opening: Mode::read(prefs.word("playback.autoskip_op")),
            ending: Mode::read(prefs.word("playback.autoskip_ed")),
            recap: prefs.on("playback.autoskip_recap"),
            preview: prefs.on("playback.autoskip_preview"),
            keep_first_and_last: prefs.word("playback.skip_keep_bookends") != "false",
        }
    }

    pub fn auto(&self, first_or_last: bool, guest: bool, marking: bool) -> Auto {
        if guest || marking {
            return Auto::default();
        }
        let kept = self.keep_first_and_last && first_or_last;
        Auto {
            opening: self.opening == Mode::Auto && !kept,
            ending: self.ending == Mode::Auto && !kept,
            recap: self.recap,
            preview: self.preview,
            chapter: true,
        }
    }

    pub fn why(&self, part: Part, first_or_last: bool, guest: bool, found: Option<&Skips>) -> Option<&'static str> {
        let ending = part == Part::Ending;
        let auto = Mode::Auto == if ending { self.ending } else { self.opening };
        let known = |found: &Skips| found.finding || found.ranges.iter().any(|s| Part::of(&s.kind) == Some(part));
        match auto {
            true if guest => Some(HOST_DECIDES),
            true if self.keep_first_and_last && first_or_last => {
                Some(if ending { "This episode keeps its ending" } else { "This episode keeps its opening" })
            }
            _ if found.is_some_and(|found| !known(found)) => Some(if ending {
                "No ending times for this episode yet"
            } else {
                "No opening times for this episode yet"
            }),
            _ => None,
        }
    }

    pub fn summary(&self) -> String {
        let (opening, ending) = (self.opening.label(), self.ending.label());
        if opening == ending {
            return opening.to_string();
        }
        format!("Openings {}, endings {}", opening.to_lowercase(), ending.to_lowercase())
    }

    fn offers(&self, kind: &str) -> bool {
        match Part::of(kind) {
            Some(Part::Opening) => self.opening != Mode::Off,
            Some(Part::Ending) => self.ending != Mode::Off,
            _ => true,
        }
    }
}

pub fn first_or_last(episode: i64, total: i64, show_finished: bool) -> bool {
    episode == 1 || show_finished && total != 0 && episode == total
}

pub fn button<'a>(skips: &'a [Skip], at: f64, choice: &Choice) -> Option<&'a Skip> {
    skips.iter().find(|s| at >= s.start && at < s.end - BUTTON_TAIL && choice.offers(&s.kind))
}

pub fn time_left(skip: &Skip, at: f64) -> f64 {
    ((skip.end - at) / (skip.end - skip.start).max(1.)).clamp(0., 1.)
}

pub fn part_at(skips: &[Skip], at: f64) -> Option<&Skip> {
    skips.iter().find(|s| at >= s.start && at < s.end)
}

pub fn ask_again(skips: &Skips) -> Option<Duration> {
    match skips {
        Skips { finding: true, .. } => Some(ASK_SOON),
        Skips { later: true, .. } => Some(ASK_LATER),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BarMark {
    pub left: f64,
    pub width: f64,
    pub words: String,
}

pub fn bar_marks(skips: &[Skip], duration: f64) -> Vec<BarMark> {
    if duration.is_nan() || duration <= 0. {
        return Vec::new();
    }
    let mark = |s: &Skip| BarMark {
        left: s.start / duration,
        width: ((s.end - s.start) / duration).max(THINNEST),
        words: format!("{} · {}–{}", part_name(&s.kind), clock(s.start), clock(s.end)),
    };
    skips.iter().map(mark).collect()
}

fn clock(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0. {
        return "0:00".into();
    }
    let all = seconds as i64;
    let (hours, minutes, seconds) = (all / 3600, all % 3600 / 60, all % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

#[derive(Clone, Debug)]
struct Taken {
    skip: Skip,
    at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct Skipper {
    done: HashSet<(String, u64)>,
    last: Option<Taken>,
    unsure: Option<Skip>,
    kept: Vec<Skip>,
}

impl Skipper {
    pub fn tick(&mut self, at: f64, skips: &[Skip], auto: Auto, now: i64) -> Option<f64> {
        self.fade(now);
        let due = |s: &&Skip| auto.takes(&s.kind) && at >= s.start && at < s.end - JUMP_TAIL;
        let skip = skips.iter().filter(due).find(|s| !self.done.contains(&key(s)))?;
        Some(self.skip(skip, now))
    }

    pub fn skip(&mut self, skip: &Skip, now: i64) -> f64 {
        self.done.insert(key(skip));
        self.settle();
        self.unsure = Some(skip.clone());
        self.last = Some(Taken { skip: skip.clone(), at: now });
        skip.end
    }

    pub fn sought(&mut self, to: f64, duration: f64) {
        let length = if duration > 0. { duration } else { f64::INFINITY };
        if self.unsure.as_ref().is_some_and(|s| to < s.end.min(length) - SEEK_SLACK) {
            self.unsure = None;
        }
    }

    pub fn offered(&mut self, now: i64) -> Option<&Skip> {
        self.fade(now);
        self.last.as_ref().map(|taken| &taken.skip)
    }

    pub fn undo(&mut self, now: i64) -> Option<Skip> {
        self.fade(now);
        let taken = self.last.take_if(|taken| now - taken.at >= GUARD)?;
        self.unsure = None;
        Some(taken.skip)
    }

    pub fn votes(&mut self, sharing: bool) -> Vec<Skip> {
        let mut kept = std::mem::take(&mut self.kept);
        kept.retain(|s| sharing && shared(s));
        kept
    }

    pub fn next_episode(&mut self) {
        self.settle();
        self.done.clear();
        self.last = None;
    }

    fn fade(&mut self, now: i64) {
        if self.last.as_ref().is_some_and(|taken| now - taken.at >= SHOWN_FOR) {
            self.settle();
            self.last = None;
        }
    }

    fn settle(&mut self) {
        self.kept.extend(self.unsure.take());
    }
}

fn key(skip: &Skip) -> (String, u64) {
    (skip.kind.clone(), (skip.start + 0.).to_bits())
}

fn shared(skip: &Skip) -> bool {
    skip.source == "aniskip" && !skip.id.is_empty()
}

pub fn can_be_wrong(skip: &Skip, sharing: bool) -> bool {
    skip.source == "found" && matches!(skip.kind.as_str(), "op" | "ed") || sharing && shared(skip)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub ending: bool,
    pub at: f64,
}

impl Mark {
    pub fn here(at: f64, duration: f64) -> Option<Self> {
        duration.is_finite().then_some(Self { ending: at >= duration / 2., at })
    }

    pub fn kind(&self) -> &'static str {
        if self.ending { "ed" } else { "op" }
    }

    fn name(&self) -> &'static str {
        if self.ending { "Ending" } else { "Opening" }
    }

    pub fn started(&self, end_key: &str) -> String {
        format!("{} starts at {} · {end_key} where it ends", self.name(), clock(self.at))
    }

    pub fn next_step(&self) -> String {
        let name = self.name().to_lowercase();
        format!("The {name} starts at {}. Play to where it ends, then:", clock(self.at))
    }

    pub fn saved(&self, saved: &SkipMarked) -> String {
        let lined = match saved.snapped.as_str() {
            "chapters" => ", lined up with the file's chapters",
            "sound" => ", lined up with the music",
            _ => "",
        };
        format!("{} saved · {}–{}{lined}", self.name(), clock(saved.start), clock(saved.end))
    }
}

pub fn start_first(start_key: &str) -> String {
    format!("{start_key} first, where the opening or ending starts")
}

pub fn mark_failed(why: &str) -> String {
    format!("Couldn't save it: {why}")
}

pub fn has_own_marks(skips: &[Skip]) -> bool {
    skips.iter().any(|s| s.source == "marked")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: &str, start: f64, end: f64, source: &str) -> Skip {
        Skip { kind: kind.into(), start, end, source: source.into(), id: "x".into() }
    }

    fn all() -> Auto {
        Auto { opening: true, ending: true, recap: true, preview: true, chapter: true }
    }

    #[test]
    fn a_part_is_skipped_once() {
        let skips = [part("op", 10., 100., "aniskip")];
        let mut skipper = Skipper::default();
        assert_eq!(skipper.tick(9.9, &skips, all(), 0), None);
        assert_eq!(skipper.tick(10., &skips, all(), 0), Some(100.));
        assert_eq!(skipper.tick(20., &skips, all(), 100), None);
        skipper.next_episode();
        assert_eq!(skipper.tick(99.7, &skips, all(), 200), None);
        assert_eq!(skipper.tick(99.5, &skips, all(), 200), Some(100.));
    }

    #[test]
    fn a_skip_left_alone_is_a_vote_and_an_undone_one_is_not() {
        let skips = [part("op", 10., 100., "aniskip")];
        let mut skipper = Skipper::default();
        skipper.tick(10., &skips, all(), 0);
        assert_eq!(skipper.undo(499), None);
        assert!(skipper.offered(4999).is_some());
        assert!(skipper.offered(5000).is_none());
        assert_eq!(skipper.votes(true).len(), 1);
        assert!(skipper.votes(true).is_empty());
        skipper.next_episode();
        skipper.tick(10., &skips, all(), 9000);
        assert_eq!(skipper.undo(9500).map(|s| s.start), Some(10.));
        assert!(skipper.offered(9500).is_none() && skipper.votes(true).is_empty());
    }

    #[test]
    fn going_back_into_a_part_takes_the_vote_away() {
        let skips = [part("ed", 10., 100., "aniskip")];
        let mut skipper = Skipper::default();
        skipper.tick(10., &skips, all(), 0);
        skipper.sought(100., 1400.);
        assert!(skipper.unsure.is_some());
        skipper.sought(60., 1400.);
        assert!(skipper.offered(6000).is_none() && skipper.votes(true).is_empty());
    }

    #[test]
    fn guests_and_people_marking_never_skip_by_themselves() {
        let choice = Choice { opening: Mode::Auto, ending: Mode::Auto, keep_first_and_last: true, ..Choice::default() };
        assert_eq!(choice.auto(false, true, false), Auto::default());
        assert_eq!(choice.auto(false, false, true), Auto::default());
        assert_eq!(choice.auto(true, false, false), Auto { chapter: true, ..Auto::default() });
        assert!(choice.auto(false, false, false).opening);
    }

    #[test]
    fn it_says_why_nothing_is_skipped() {
        let choice = Choice { opening: Mode::Auto, keep_first_and_last: true, ..Choice::default() };
        let found = Skips { ranges: vec![part("op", 0., 90., "")], ..Skips::default() };
        let why = |part, first, guest| choice.why(part, first, guest, Some(&found));
        assert_eq!(why(Part::Opening, false, false), None);
        assert_eq!(why(Part::Opening, true, false), Some("This episode keeps its opening"));
        assert_eq!(why(Part::Opening, true, true), Some(HOST_DECIDES));
        assert_eq!(why(Part::Ending, true, true), Some("No ending times for this episode yet"));
        assert_eq!(choice.why(Part::Ending, false, false, None), None);
        let looking = Skips { finding: true, ..Skips::default() };
        assert_eq!(choice.why(Part::Ending, false, false, Some(&looking)), None);
    }

    #[test]
    fn only_a_finished_show_has_a_last_episode() {
        assert!(first_or_last(1, 0, false) && first_or_last(12, 12, true));
        assert!(!first_or_last(12, 12, false) && !first_or_last(0, 0, true));
    }

    #[test]
    fn the_button_hides_for_parts_that_are_off() {
        let skips = [part("op", 0., 90., ""), part("recap", 0., 30., "")];
        let choice = Choice { opening: Mode::Off, ..Choice::default() };
        assert_eq!(button(&skips, 5., &choice).map(button_words).as_deref(), Some("Skip recap"));
        assert_eq!(button(&skips, 5., &Choice::default()).map(button_words).as_deref(), Some("Skip opening"));
        assert!(button(&skips, 29.5, &choice).is_none());
    }

    #[test]
    fn marks_say_what_they_do() {
        let mark = Mark::here(83.4, 1400.).unwrap();
        assert_eq!(mark.started("]"), "Opening starts at 1:23 · ] where it ends");
        let saved = SkipMarked { start: 83., end: 173., snapped: "sound".into(), ..SkipMarked::default() };
        assert_eq!(mark.saved(&saved), "Opening saved · 1:23–2:53, lined up with the music");
        assert_eq!(Mark::here(700., 1400.).unwrap().kind(), "ed");
        assert!(Mark::here(1., f64::NAN).is_none());
    }

    #[test]
    fn the_bar_shows_every_part() {
        let marks = bar_marks(&[part("op", 100., 190., ""), part("odd", 0., 1., "")], 1000.);
        assert_eq!((marks[0].left, marks[0].width), (0.1, 0.09));
        assert_eq!(marks[0].words, "Opening · 1:40–3:10");
        assert_eq!((marks[1].width, marks[1].words.as_str()), (0.004, "odd · 0:00–0:01"));
        assert!(bar_marks(&[part("op", 1., 2., "")], f64::NAN).is_empty());
    }
}
