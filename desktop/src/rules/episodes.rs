use std::collections::{BTreeMap, BTreeSet};

use super::downloads::{self, Sections};
use super::library::{clock_time, grouped, tenths};
use super::schedule::Clock;
use crate::server::downloads::{Download, Queue, QueueState, Remove};
use crate::server::episodes::Episode;

pub const PAGE: usize = 50;
pub const PLANNED: &str = "No episode details yet, so numbers may not match every release.";
pub const PLANNED_WHY: &str = "Yoru knows only how many episodes the show has, so it numbers them itself, \
    and a release may count them differently.";
pub const PLANNED_SOME: &str = "Episodes Yoru hasn't matched to a release yet say \"Not found yet\".";
pub const UNSEARCHED: &str = "Hidden titles aren't searched.";

const SEARCHABLE: usize = 12;
const DAY: i64 = 86_400_000;

fn air_date(clock: &Clock, unix: i64) -> String {
    let date = clock.date(unix);
    let year = if date.year() == clock.today().year() { "" } else { ", %Y" };
    date.strftime(&format!("%b %-d{year}")).to_string()
}

fn comes_out(clock: &Clock, air: Option<i64>, time: bool) -> String {
    let Some(unix) = air else { return "Not out yet".into() };
    if unix.saturating_mul(1000).saturating_sub(clock.now_millis) < DAY {
        return format!("Out {}", clock.relative(unix));
    }
    let day = clock.date(unix).strftime("%a, %b %-d");
    if time { format!("Out {day}, {}", clock.time(unix)) } else { format!("Out {day}") }
}

pub fn passed_over(episode: &Episode) -> bool {
    episode.filler == "filler" || episode.recap
}

pub fn in_hand(episode: &Episode) -> bool {
    episode.on_disk || episode.local
}

pub fn shown_number(episode: &Episode) -> i64 {
    if episode.display != 0 { episode.display } else { episode.number }
}

pub fn title(episode: &Episode) -> Option<&str> {
    word(&episode.title_en).or_else(|| word(&episode.title_ja))
}

fn word(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|text| !text.is_empty())
}

fn airs(episode: &Episode) -> Option<i64> {
    episode.air_date.filter(|at| *at != 0)
}

pub fn has_secret(episode: &Episode) -> bool {
    let told = [&episode.title_en, &episode.title_ja, &episode.overview, &episode.still];
    episode.spoiler && told.into_iter().any(|text| word(text).is_some())
}

pub fn not_out_yet(episode: &Episode, now: i64, unreleased: bool) -> bool {
    match airs(episode) {
        _ if in_hand(episode) => false,
        Some(at) => at.saturating_mul(1000) > now,
        None => unreleased && !episode.watched && !episode.found,
    }
}

pub fn not_out_numbers(episodes: &[Episode], now: i64) -> BTreeSet<i64> {
    let mut later = BTreeSet::new();
    for episode in episodes {
        let known = airs(episode).is_some() || in_hand(episode) || episode.watched || episode.found;
        if not_out_yet(episode, now, false) || (!later.is_empty() && !known) {
            later.insert(episode.number);
        }
    }
    later
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pull {
    Downloading,
    Queued,
    Paused,
    Ahead,
}

impl Pull {
    pub fn word(self) -> &'static str {
        match self {
            Self::Downloading => "Downloading",
            Self::Queued => "Queued for download",
            Self::Paused => "Download paused",
            Self::Ahead => "Loaded ahead",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stock {
    pub pulls: BTreeMap<i64, (Pull, i64)>,
    pub busy: BTreeSet<i64>,
    pub failed: BTreeSet<i64>,
    pub waiting: i64,
    pub paused: bool,
    pub(super) lined: BTreeSet<i64>,
    pub(super) going: BTreeSet<i64>,
    pub(super) begun: BTreeSet<i64>,
    staying: BTreeSet<i64>,
}

fn numbers(row: &Download) -> impl Iterator<Item = i64> {
    row.episodes.iter().filter_map(|key| key.trim().parse().ok())
}

impl Stock {
    pub fn of(anime_id: i64, sections: &Sections, queue: &Queue, deletes_downloads: bool) -> Self {
        let own = |rows| <[downloads::Row]>::iter(rows).filter(move |row| row.anime_id == anime_id);
        let in_show = |rows| own(rows).flat_map(|row| numbers(row));
        let whole: BTreeSet<i64> = in_show(&sections.finished).collect();
        let new = |number: &i64| !whole.contains(number);
        let mut stock = Self { paused: queue.paused, ..Self::default() };
        stock.waiting = queue.waiting.get(&anime_id.to_string()).copied().unwrap_or(0);

        let ahead = own(&sections.ahead).map(|row| (row, Pull::Ahead));
        let held = own(&sections.held).map(|row| match row.wish_state() {
            Some(QueueState::Pending) => (row, Pull::Queued),
            _ => (row, Pull::Paused),
        });
        let active = own(&sections.active);
        let active = active.map(|row| (row, if row.after.is_empty() { Pull::Downloading } else { Pull::Queued }));
        for (row, pull) in ahead.chain(held).chain(active) {
            stock.pulls.extend(numbers(row).filter(new).map(|number| (number, (pull, row.percent.floor() as i64))));
        }
        stock.going = in_show(&sections.held).chain(in_show(&sections.active)).filter(new).collect();
        let stopped = sections.failed.iter().filter(|item| item.anime_id() == anime_id && item.row().is_some());
        let stopped = stopped.filter_map(|item| Some(item.wish()?.episode));
        stock.begun = in_show(&sections.ahead).chain(stopped).filter(new).collect();

        for item in queue.items.iter().filter(|item| item.anime_id == anime_id) {
            if item.state != QueueState::Failed {
                stock.lined.insert(item.episode);
            } else if new(&item.episode) {
                stock.failed.insert(item.episode);
            }
        }
        let moving = stock.pulls.iter().filter(|(_, (pull, _))| *pull != Pull::Ahead).map(|(number, _)| *number);
        stock.busy = moving.chain(stock.lined.iter().copied()).collect();
        if !deletes_downloads {
            let loose = own(&sections.finished).filter(|row| !row.kept).flat_map(|row| numbers(row)).collect();
            stock.staying = whole.difference(&loose).copied().collect();
        }
        stock
    }

    pub fn has(&self, episode: &Episode) -> bool {
        let number = episode.number;
        episode.local || (episode.on_disk && !self.pulls.contains_key(&number) && !self.failed.contains(&number))
    }

    fn arriving(&self, number: i64) -> bool {
        self.pulls.get(&number).is_some_and(|(pull, _)| *pull != Pull::Queued)
    }

    pub fn can_take(&self, episode: &Episode) -> bool {
        let number = episode.number;
        let ahead = self.pulls.get(&number).is_some_and(|(pull, _)| *pull == Pull::Ahead);
        !episode.local && (!episode.on_disk || self.failed.contains(&number) || ahead)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Unwatched,
    Downloaded,
}

impl Filter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Unwatched => "Unwatched",
            Self::Downloaded => "Downloaded",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Search {
    #[default]
    None,
    Jump(i64),
    Range(i64, i64),
    Words(String),
}

impl Search {
    pub fn read(typed: &str) -> Self {
        let text = typed.trim().to_lowercase();
        if text.is_empty() {
            return Self::None;
        }
        Self::numbers(&text).unwrap_or(Self::Words(text))
    }

    fn numbers(text: &str) -> Option<Self> {
        let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
        let (first, rest) = text.split_at(end);
        let from = whole(first).filter(|from| *from > 0)?;
        let rest = rest.trim_start();
        if rest.is_empty() {
            return Some(Self::Jump(from));
        }
        let last = rest.strip_prefix(['-', '\u{2013}'])?.trim_start();
        if last.is_empty() {
            return Some(Self::Jump(from));
        }
        let to = whole(last)?;
        Some(if to >= from { Self::Range(from, to) } else { Self::Jump(from) })
    }

    pub fn narrows(&self) -> bool {
        matches!(self, Self::Range(..) | Self::Words(_))
    }
}

fn whole(digits: &str) -> Option<i64> {
    let plain = !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit());
    plain.then(|| digits.parse().unwrap_or(i64::MAX))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub filter: Filter,
    pub search: Search,
    pub no_filler: bool,
    pub newest: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Listed<'a> {
    pub all: &'a [Episode],
    pub shown: Vec<&'a Episode>,
    pub coming: Option<i64>,
    first_left: Option<(i64, i64)>,
    last_seen: Option<(i64, i64)>,
    all_planned: bool,
}

impl<'a> Listed<'a> {
    pub fn of(all: &'a [Episode], now: i64, unreleased: bool) -> Self {
        let mut listed = Self { all, ..Self::default() };
        for episode in all {
            let known = airs(episode).is_some() || in_hand(episode) || episode.watched || episode.found;
            if not_out_yet(episode, now, unreleased) || (listed.coming.is_some() && !known) {
                if listed.coming.is_some() {
                    continue;
                }
                listed.coming = Some(episode.number);
            }
            listed.shown.push(episode);
        }
        let numbers = |episode: &Episode| (episode.number, shown_number(episode));
        let first_left = listed.out().find(|episode| !episode.watched).map(numbers);
        listed.first_left = first_left;
        listed.last_seen = listed.shown.iter().rfind(|episode| episode.watched).map(|episode| numbers(episode));
        listed.all_planned = listed.out().next().is_some() && listed.out().all(|episode| episode.planned);
        listed
    }

    pub fn is_out(&self, number: i64) -> bool {
        self.coming != Some(number)
    }

    pub fn out(&self) -> impl DoubleEndedIterator<Item = &'a Episode> + '_ {
        self.shown.iter().copied().filter(|episode| self.is_out(episode.number))
    }

    pub fn has_both(&self) -> bool {
        self.out().any(passed_over) && !self.out().all(passed_over)
    }

    pub fn stills(&self) -> bool {
        self.shown.iter().any(|episode| word(&episode.still).is_some())
    }

    pub fn searchable(&self) -> bool {
        self.all.len() > SEARCHABLE
    }

    pub fn sortable(&self) -> bool {
        self.shown.len() > PAGE
    }

    pub fn planned(&self) -> Option<bool> {
        self.out().any(|episode| episode.planned).then_some(self.all_planned)
    }
}

#[derive(Clone, Debug)]
pub struct Scene<'a> {
    pub listed: &'a Listed<'a>,
    pub stock: &'a Stock,
    pub clock: &'a Clock,
    pub playing: Option<i64>,
    pub next: Option<i64>,
    pub lined_up: &'a BTreeSet<i64>,
    pub revealed: &'a BTreeSet<i64>,
    pub removal: Remove,
    pub compact: bool,
    pub guest: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Found<'a> {
    pub rows: Vec<&'a Episode>,
    pub only_filler: bool,
    pub unsearched: bool,
    pub sought: Option<i64>,
    pub lean: bool,
    newest: bool,
}

impl Found<'_> {
    pub fn index(&self, number: i64) -> Option<usize> {
        self.rows.iter().position(|episode| episode.number == number)
    }

    pub fn start(&self, number: i64) -> Option<usize> {
        let after = || self.rows.iter().position(|episode| episode.number > number);
        self.index(number).or_else(|| if self.lean && !self.newest { after() } else { None })
    }

    pub fn ranges(&self, size: usize) -> Vec<String> {
        let ends = |rows: &[&Episode]| Some((rows.first()?.display, rows.last()?.display));
        let pages = self.rows.chunks(size.max(1)).filter_map(ends);
        pages.map(|(first, last)| format!("{first} to {last}")).collect()
    }

    pub fn anchor(&self, top: usize) -> Option<i64> {
        let stays = |rows: &[&Episode]| rows.iter().find(|episode| !passed_over(episode)).map(|e| e.number);
        let below = self.rows.get(top..).and_then(stays);
        below.or_else(|| stays(&self.rows)).or_else(|| self.rows.first().map(|episode| episode.number))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub text: String,
    pub show_all: bool,
    pub drop_no_filler: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub text: String,
    pub more: Vec<String>,
    pub done: bool,
    pub part: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub question: String,
    pub yes: String,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub episode: i64,
    pub watched: bool,
    pub label: String,
    pub name: String,
    pub ask: Option<Ask>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spoilers {
    pub label: &'static str,
    pub value: &'static str,
}

impl<'a> Scene<'a> {
    pub fn is_secret(&self, episode: &Episode) -> bool {
        let number = episode.number;
        has_secret(episode) && self.playing != Some(number) && !self.revealed.contains(&number)
    }

    pub fn find(&self, view: &View) -> Found<'a> {
        let lean = !self.compact && view.no_filler && self.listed.has_both();
        let newest = view.newest && self.listed.sortable();
        let mut found = Found { lean, newest, ..Found::default() };
        for &episode in &self.listed.shown {
            let number = shown_number(episode);
            let kept = match view.filter {
                Filter::All => true,
                Filter::Unwatched => !episode.watched,
                Filter::Downloaded => self.stock.has(episode),
            };
            let fits = match &view.search {
                Search::Words(_) if self.is_secret(episode) => {
                    found.unsearched = true;
                    false
                }
                Search::Words(text) => reads(episode).contains(text.as_str()),
                Search::Range(from, to) => (*from..=*to).contains(&number),
                _ => true,
            };
            if !kept || !fits {
                continue;
            }
            if lean && passed_over(episode) {
                found.only_filler = true;
            } else {
                found.rows.push(episode);
            }
        }
        found.only_filler &= found.rows.is_empty();
        if newest {
            found.rows.reverse();
        }
        if let Search::Jump(wanted) = view.search {
            found.sought = found.rows.iter().find(|e| shown_number(e) == wanted).map(|e| e.number);
        }
        found
    }

    pub fn empty(&self, view: &View, found: &Found) -> &'static str {
        match view.filter {
            _ if found.only_filler => "Only filler here. Turn off No filler to see it.",
            _ if view.search != Search::None => "No episode matches that.",
            Filter::All => "No episode matches that.",
            Filter::Unwatched => "All caught up.",
            Filter::Downloaded => "Nothing downloaded yet.",
        }
    }

    pub fn note(&self, view: &View, found: &Found, total: i64) -> Option<Note> {
        let plain = |text: String| Some(Note { text, show_all: false, drop_no_filler: false });
        let wanted = match view.search {
            Search::Jump(wanted) if found.sought.is_none() => wanted,
            Search::Range(..) | Search::Words(_) if !found.rows.is_empty() => {
                let count = found.rows.len();
                let plural = if count == 1 { "" } else { "s" };
                return plain(format!("{} episode{plural} found", grouped(count as i64)));
            }
            _ => return None,
        };
        let Some(elsewhere) = self.listed.shown.iter().find(|episode| shown_number(episode) == wanted) else {
            let last = self.listed.all.iter().map(shown_number).fold(total, i64::max);
            let known = wanted <= last;
            return plain(match known {
                true => format!("Episode {wanted} isn't out yet."),
                false => format!("There is no episode {wanted}."),
            });
        };
        let left_out = found.lean && passed_over(elsewhere);
        let text = match view.filter {
            _ if left_out && elsewhere.recap => format!("Episode {wanted} is a recap."),
            _ if left_out => format!("Episode {wanted} is filler."),
            Filter::Unwatched => format!("Episode {wanted} isn't in Unwatched."),
            _ => format!("Episode {wanted} isn't in Downloaded."),
        };
        Some(Note { text, show_all: true, drop_no_filler: left_out })
    }

    pub fn filters(&self, chosen: Filter) -> Vec<Filter> {
        let watched = self.listed.out().any(|episode| episode.watched);
        let stored = self.listed.out().any(|episode| self.stock.has(episode));
        let offered = |filter: &Filter| match filter {
            Filter::All => true,
            Filter::Unwatched => watched || chosen == *filter,
            Filter::Downloaded => stored || chosen == *filter,
        };
        [Filter::All, Filter::Unwatched, Filter::Downloaded].into_iter().filter(offered).collect()
    }

    pub fn spoilers(&self, shown_here: bool, shown_everywhere: bool) -> Option<Spoilers> {
        let all = self.listed.all;
        let back = shown_here && !shown_everywhere && all.iter().any(|episode| !episode.watched);
        (back || all.iter().any(has_secret)).then_some(match shown_here {
            true => Spoilers { label: "Hide spoilers again", value: "" },
            false => Spoilers { label: "Show all titles", value: "off" },
        })
    }

    pub fn summary(&self, total: i64) -> Summary {
        let out = self.listed.out().count();
        let watched = self.listed.out().filter(|episode| episode.watched).count();
        let stored = self.listed.out().filter(|episode| self.stock.has(episode)).count();
        let done = out > 0 && watched == out;
        let coming = total.max(self.listed.all.len() as i64) > out as i64;
        let text = match out {
            0 => "None out yet".into(),
            1 if done => "Watched".into(),
            _ if done => format!("All {out} watched"),
            _ if coming => format!("{watched} watched of {out} out"),
            _ => format!("{watched} of {out} watched"),
        };
        let whole = (total > out as i64).then(|| format!("{total} in total"));
        let here = (stored > 0).then(|| format!("{stored} downloaded"));
        let part = if out > 0 { watched as f64 / out as f64 } else { 0. };
        Summary { text, more: whole.into_iter().chain(here).collect(), done, part }
    }

    fn deletes(&self, from: i64, to: i64) -> bool {
        let goes = |episode: &&&Episode| episode.on_disk && !self.stock.staying.contains(&episode.number);
        let mut going = self.listed.shown.iter().filter(goes);
        match self.removal {
            Remove::Now => going.any(|episode| !episode.watched && (from..=to).contains(&episode.number)),
            Remove::KeepTwo => going.any(|episode| episode.number <= to.saturating_sub(2)),
            _ => false,
        }
    }

    pub fn unfound(&self, episode: &Episode) -> Option<String> {
        missing(self, episode)
    }

    pub fn mark_all(&self) -> Option<Mark> {
        let last = self.listed.out().next_back().filter(|last| !last.watched)?;
        let (first, from) = self.listed.first_left.filter(|(first, _)| *first < last.number)?;
        let to = shown_number(last);
        let note = if self.deletes(first, last.number) { "Deletes their files" } else { "" };
        let (question, yes) = (format!("Mark {from} to {to} watched?"), format!("Mark {from}–{to}"));
        let ask = Ask { question, yes, note: note.into() };
        let label = String::from("Mark all watched");
        Some(Mark { episode: last.number, watched: true, name: label.clone(), label, ask: Some(ask) })
    }

    pub fn mark(&self, episode: &Episode) -> Mark {
        let (number, shown) = (episode.number, shown_number(episode));
        let before = self.listed.first_left.filter(|(first, _)| *first < number && self.listed.is_out(number));
        let after = self.listed.last_seen.filter(|(last, _)| *last > number);
        let (label, yes, spans) = match (episode.watched, before, after) {
            (true, _, Some((_, to))) => {
                (format!("Mark {shown} to {to} not watched"), format!("Unmark {shown}–{to}"), true)
            }
            (true, _, None) => ("Mark not watched".into(), format!("Unmark {shown}"), false),
            (false, Some((_, from)), _) => {
                (format!("Mark {from} to {shown} watched"), format!("Mark {from}–{shown}"), true)
            }
            (false, None, _) => ("Mark watched".into(), format!("Mark {shown}"), false),
        };
        let deletes = !episode.watched && self.deletes(before.map_or(number, |(first, _)| first), number);
        let note = match (deletes, spans) {
            (false, _) => "",
            (true, true) => "Deletes files",
            (true, false) => "Deletes a file",
        };
        let state = if episode.watched { "not watched" } else { "watched" };
        let name = if spans { label.clone() } else { format!("Mark episode {shown} {state}") };
        let ask = (spans || deletes).then(|| Ask { question: format!("{label}?"), yes, note: note.into() });
        Mark { episode: number, watched: !episode.watched, label, name, ask }
    }

    pub fn row(&self, episode: &Episode) -> Row {
        Row::of(self, episode)
    }
}

fn reads(episode: &Episode) -> String {
    let told = [&episode.title_en, &episode.title_ja, &episode.overview];
    told.map(|text| text.as_deref().unwrap_or_default()).join(" ").to_lowercase()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    ComesOut,
    Playing,
    Resume,
    Next,
    Watched,
    LinedUp,
    Filler,
    Mixed,
    Recap,
    NotFound,
    Pulled(Pull),
    Failed,
    Downloaded,
    LocalFile,
    OnDevice,
    ToDevice,
    DeviceFailed,
    Length,
    Aired,
    Score,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Play,
    Mark,
    Select,
    LineUp(bool),
    Download,
    Reveal(bool),
    Discuss(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub act: Act,
    pub label: String,
    pub note: String,
    pub enabled: bool,
    pub divider: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub number: i64,
    pub shown: i64,
    pub title: String,
    pub named: bool,
    pub hidden: bool,
    pub synopsis: String,
    pub out: bool,
    pub played: f64,
    pub watched: bool,
    pub facts: Vec<(Fact, String)>,
    pub mark: Mark,
    pub download: Option<Pulling>,
    pub choices: Vec<Choice>,
    pub spoken: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pulling {
    pub label: &'static str,
    pub queued: bool,
}

impl Row {
    fn of(scene: &Scene, episode: &Episode) -> Self {
        let (number, shown) = (episode.number, shown_number(episode));
        let out = scene.listed.is_out(number);
        let hidden = scene.is_secret(episode);
        let own = title(episode);
        let title = match own {
            Some(_) if hidden => "Title hidden".into(),
            Some(own) => own.to_string(),
            None => format!("Episode {shown}"),
        };
        let resume = (episode.resumable && out).then_some(episode.position);
        let played = match resume {
            Some(at) if episode.duration > 0. => (at / episode.duration * 100.).min(100.),
            _ if episode.watched => 100.,
            _ => 0.,
        };
        let mark = scene.mark(episode);
        let queued = scene.stock.busy.contains(&number);
        let pull = scene.stock.pulls.get(&number).map(|(pull, _)| *pull);
        let download = (out && scene.stock.can_take(episode)).then(|| Pulling {
            label: match pull {
                _ if !queued => download_label(scene.guest),
                Some(pull) => pull.word(),
                None => Pull::Queued.word(),
            },
            queued,
        });
        let named = own.is_some();
        let synopsis = match word(&episode.overview) {
            None => String::new(),
            _ if scene.compact => String::new(),
            _ if hidden && named => "Title and synopsis hidden to avoid spoilers".into(),
            _ if hidden => "Synopsis hidden to avoid spoilers".into(),
            Some(text) => text.to_string(),
        };
        let facts = facts(scene, episode, resume);
        let choices = choices(scene, episode, &mark, hidden);
        let spoken = spoken(scene, episode, &title, hidden, resume);
        let watched = episode.watched;
        Self {
            number,
            shown,
            title,
            named,
            hidden,
            synopsis,
            out,
            played,
            watched,
            facts,
            mark,
            download,
            choices,
            spoken,
        }
    }

    pub fn heading(&self, stills: bool) -> String {
        if stills && self.named { format!("{}. {}", self.shown, self.title) } else { self.title.clone() }
    }
}

fn download_label(guest: bool) -> &'static str {
    if guest { "Download to the PC" } else { "Download" }
}

fn missing(scene: &Scene, episode: &Episode) -> Option<String> {
    let number = episode.number;
    let absent = episode.missing && scene.playing != Some(number) && !scene.stock.arriving(number);
    let known = episode.found || in_hand(episode) || episode.watched;
    let unmatched = !scene.listed.all_planned && episode.planned && !known;
    let checked = || match episode.checked_at {
        0 => "Not found yet".to_string(),
        at => format!("Not found yet · checked {}", scene.clock.since(at)),
    };
    (absent || unmatched).then(checked)
}

fn stored(scene: &Scene, episode: &Episode) -> Option<(Fact, String)> {
    let number = episode.number;
    let pull = scene.stock.pulls.get(&number).filter(|_| !episode.local);
    Some(match pull {
        Some((pull, percent)) if *percent > 0 && *pull != Pull::Ahead => {
            (Fact::Pulled(*pull), format!("{} {percent}%", pull.word()))
        }
        Some((pull, _)) => (Fact::Pulled(*pull), pull.word().into()),
        None if scene.stock.failed.contains(&number) && !episode.local => (Fact::Failed, "Download failed".into()),
        None if episode.on_disk => (Fact::Downloaded, "Downloaded".into()),
        None if episode.local => (Fact::LocalFile, "Local file".into()),
        None if scene.stock.busy.contains(&number) => (Fact::Pulled(Pull::Queued), Pull::Queued.word().into()),
        None => return None,
    })
}

fn score(episode: &Episode) -> Option<String> {
    episode.score.filter(|score| *score != 0. && score.is_finite()).map(tenths)
}

fn facts(scene: &Scene, episode: &Episode, resume: Option<f64>) -> Vec<(Fact, String)> {
    let number = episode.number;
    let out = scene.listed.is_out(number);
    let listed = scene.lined_up.contains(&number);
    let mut facts = Vec::new();
    let mut say = |fact: Fact, text: String| facts.push((fact, text));
    match resume {
        _ if !out => say(Fact::ComesOut, comes_out(scene.clock, airs(episode), true)),
        _ if scene.playing == Some(number) => say(Fact::Playing, "Now playing".into()),
        Some(at) => say(Fact::Resume, format!("Resume {}", clock_time(at))),
        None if listed => {}
        None if scene.next == Some(number) => say(Fact::Next, "Next".into()),
        None if episode.watched && !scene.compact => say(Fact::Watched, "Watched".into()),
        None => {}
    }
    if listed {
        say(Fact::LinedUp, "In Up next".into());
    }
    match episode.filler.as_str() {
        "mixed" => say(Fact::Mixed, "Mixed".into()),
        "filler" => say(Fact::Filler, "Filler".into()),
        _ => {}
    }
    if episode.recap {
        say(Fact::Recap, "Recap".into());
    }
    if !out {
        return facts;
    }
    if let Some(text) = missing(scene, episode) {
        say(Fact::NotFound, text);
    }
    if let Some((fact, text)) = stored(scene, episode) {
        say(fact, text);
    }
    if let Some(minutes) = episode.runtime.filter(|minutes| *minutes != 0) {
        say(Fact::Length, format!("{minutes} min"));
    }
    if let Some(at) = airs(episode).filter(|_| !scene.compact) {
        say(Fact::Aired, air_date(scene.clock, at));
    }
    if let Some(score) = score(episode) {
        say(Fact::Score, format!("★ {score}/5"));
    }
    facts
}

fn choices(scene: &Scene, episode: &Episode, mark: &Mark, hidden: bool) -> Vec<Choice> {
    let number = episode.number;
    let out = scene.listed.is_out(number);
    let playing = scene.playing == Some(number);
    let listed = scene.lined_up.contains(&number);
    let queued = scene.stock.busy.contains(&number);
    let when = if out { String::new() } else { comes_out(scene.clock, airs(episode), false) };
    let mut choices: Vec<Choice> = Vec::new();
    let mut offer = |act: Act, label: &str, note: &str, enabled: bool, divider: bool| {
        choices.push(Choice { act, label: label.into(), note: note.into(), enabled, divider });
    };
    if !playing {
        offer(Act::Play, "Play", &when, out, true);
    }
    offer(Act::Mark, &mark.label, "", out, true);
    if !scene.compact {
        offer(Act::Select, "Select", "", out, true);
    }
    let line_up = if listed { "Remove from Up next" } else { "Add to Up next" };
    offer(Act::LineUp(!listed), line_up, "", out || listed, scene.compact);
    if scene.stock.can_take(episode) {
        let label = if queued { Pull::Queued.word() } else { download_label(scene.guest) };
        offer(Act::Download, label, &when, out && !queued, false);
    }
    let secret = has_secret(episode) && !playing;
    if secret {
        let what = match (title(episode), word(&episode.overview)) {
            (Some(_), _) => "title and synopsis",
            (None, Some(_)) => "synopsis",
            (None, None) => "picture",
        };
        offer(Act::Reveal(hidden), &format!("{} {what}", if hidden { "Show" } else { "Hide" }), "", true, true);
    }
    if let Some(link) = word(&episode.forum_url) {
        offer(Act::Discuss(link.into()), "Discuss on MyAnimeList", "", true, !secret);
    }
    choices
}

fn spoken(scene: &Scene, episode: &Episode, title: &str, hidden: bool, resume: Option<f64>) -> String {
    let (number, shown) = (episode.number, shown_number(episode));
    let name = if hidden { format!("Episode {shown}") } else { format!("Episode {shown}: {title}") };
    let state = match number {
        _ if scene.playing == Some(number) => "playing",
        _ if scene.next == Some(number) => "next",
        _ => "",
    };
    let kind = match episode.filler.as_str() {
        "mixed" => "part filler",
        "filler" => "filler",
        _ => "",
    };
    let words = [
        name,
        state.into(),
        if episode.watched { "watched".into() } else { String::new() },
        resume.map(|at| format!("resume at {}", clock_time(at))).unwrap_or_default(),
        stored(scene, episode).map(|(_, text)| text.to_lowercase()).unwrap_or_default(),
        if scene.lined_up.contains(&number) { "in Up next".into() } else { String::new() },
        episode.runtime.filter(|m| *m != 0).map(|m| format!("{m} minutes")).unwrap_or_default(),
        score(episode).map(|score| format!("rated {score} of 5")).unwrap_or_default(),
        missing(scene, episode).unwrap_or_default().to_lowercase(),
        kind.into(),
        if episode.recap { "recap".into() } else { String::new() },
    ];
    words.into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;

    const NOW: i64 = 1_798_545_600;

    fn clock() -> Clock {
        Clock { now_millis: NOW * 1000, zone: TimeZone::UTC, hour24: false }
    }

    fn season(count: i64, watched: i64) -> Vec<Episode> {
        let one = |number: i64| Episode {
            number,
            display: number,
            air_date: Some(NOW + (number - count) * 86_400),
            watched: number <= watched,
            title_en: Some(format!("Part {number}")),
            ..Episode::default()
        };
        (1..=count).map(one).collect()
    }

    fn look<T>(episodes: &[Episode], stock: &Stock, removal: Remove, see: impl Fn(&Scene) -> T) -> T {
        let listed = Listed::of(episodes, NOW * 1000, false);
        let (none, clock) = (BTreeSet::new(), clock());
        see(&Scene {
            listed: &listed,
            stock,
            clock: &clock,
            playing: None,
            next: None,
            lined_up: &none,
            revealed: &none,
            removal,
            compact: false,
            guest: false,
        })
    }

    fn typed(text: &str) -> View {
        View { search: Search::read(text), ..View::default() }
    }

    #[test]
    fn reads_what_is_typed() {
        assert_eq!(Search::read(" 012 "), Search::Jump(12));
        assert_eq!([Search::read("12 – 24"), Search::read("24-12")], [Search::Range(12, 24), Search::Jump(24)]);
        assert_eq!(Search::read(" The End"), Search::Words("the end".into()));
        assert_eq!(Search::read("  "), Search::None);
        assert_eq!(Search::read("99999999999999999999"), Search::Jump(i64::MAX));
    }

    #[test]
    fn lists_what_is_out_and_the_next_one() {
        let mut episodes = season(5, 2);
        for episode in &mut episodes[3..] {
            episode.air_date = Some(NOW + 3600);
        }
        let listed = Listed::of(&episodes, NOW * 1000, false);
        assert_eq!((listed.shown.len(), listed.coming, listed.out().count()), (4, Some(4), 3));
        let row = look(&episodes, &Stock::default(), Remove::Never, |scene| scene.row(&episodes[3]));
        assert!(!row.out && row.download.is_none());
        assert_eq!(row.facts[0].0, Fact::ComesOut);
    }

    #[test]
    fn finds_jumps_and_ranges() {
        let mut episodes = season(120, 0);
        episodes[29].filler = "filler".into();
        let stock = Stock::default();
        look(&episodes, &stock, Remove::Never, |scene| {
            let all = scene.find(&View::default());
            assert_eq!(all.ranges(PAGE), ["1 to 50", "51 to 100", "101 to 120"]);
            let view = View { no_filler: true, ..typed("30") };
            let found = scene.find(&view);
            let note = scene.note(&view, &found, 0).unwrap();
            assert_eq!(note.text, "Episode 30 is filler.");
            assert!(note.show_all && note.drop_no_filler);
            assert_eq!(found.start(30), Some(29));
            assert_eq!(found.rows[29].number, 31);
            let far = typed("99999999999999999999");
            assert!(scene.note(&far, &scene.find(&far), 0).unwrap().text.starts_with("There is no episode"));
            let some = typed("3-7");
            assert_eq!(scene.note(&some, &scene.find(&some), 0).unwrap().text, "5 episodes found");
        });
    }

    #[test]
    fn stays_near_the_top_row_when_filler_goes() {
        let mut episodes = season(6, 0);
        episodes[2].filler = "filler".into();
        episodes[3].filler = "filler".into();
        let anchor =
            |top| look(&episodes, &Stock::default(), Remove::Never, |scene| scene.find(&View::default()).anchor(top));
        assert_eq!((anchor(2), anchor(0), anchor(99)), (Some(5), Some(1), Some(1)));
    }

    #[test]
    fn asks_before_marking_many_or_deleting() {
        let mut episodes = season(4, 1);
        episodes[2].on_disk = true;
        let stock = Stock::default();
        let ask = look(&episodes, &stock, Remove::Now, |scene| scene.mark(&episodes[2]).ask).unwrap();
        assert_eq!(ask.question, "Mark 2 to 3 watched?");
        assert_eq!((ask.yes.as_str(), ask.note.as_str()), ("Mark 2–3", "Deletes files"));
        let plain = look(&episodes, &stock, Remove::Now, |scene| scene.mark(&episodes[1]));
        assert_eq!((plain.name.as_str(), plain.ask), ("Mark episode 2 watched", None));
        let all = look(&episodes, &stock, Remove::Never, |scene| scene.mark_all()).unwrap();
        assert_eq!((all.episode, all.ask.unwrap().yes), (4, "Mark 2–4".into()));
    }

    #[test]
    fn hides_spoilers_until_shown() {
        let mut episodes = season(3, 0);
        episodes[2].spoiler = true;
        episodes[2].overview = Some("They win".into());
        look(&episodes, &Stock::default(), Remove::Never, |scene| {
            let row = scene.row(&episodes[2]);
            assert_eq!((row.title.as_str(), row.hidden), ("Title hidden", true));
            assert_eq!(row.synopsis, "Title and synopsis hidden to avoid spoilers");
            assert!(!row.spoken.contains("Part 3"));
            assert!(scene.find(&typed("part 3")).unsearched);
            assert_eq!(scene.spoilers(false, false).map(|own| own.label), Some("Show all titles"));
        });
    }

    #[test]
    fn says_what_is_downloading() {
        let mut episodes = season(2, 0);
        episodes[1].on_disk = true;
        let mut stock = Stock::default();
        stock.pulls.insert(1, (Pull::Downloading, 42));
        stock.busy.insert(1);
        stock.failed.insert(2);
        look(&episodes, &stock, Remove::Never, |scene| {
            let first = scene.row(&episodes[0]);
            assert!(first.facts.contains(&(Fact::Pulled(Pull::Downloading), "Downloading 42%".into())));
            assert_eq!(first.download, Some(Pulling { label: "Downloading", queued: true }));
            let second = scene.row(&episodes[1]);
            assert!(second.facts.contains(&(Fact::Failed, "Download failed".into())));
            assert_eq!(second.download, Some(Pulling { label: "Download", queued: false }));
        });
    }

    #[test]
    fn sums_up_the_season() {
        let say = |episodes: &[Episode], total| {
            let told = look(episodes, &Stock::default(), Remove::Never, |scene| scene.summary(total));
            (told.text, told.more, told.done)
        };
        assert_eq!(say(&season(3, 1), 12), ("1 watched of 3 out".into(), vec!["12 in total".into()], false));
        assert_eq!(say(&season(3, 1), 3).0, "1 of 3 watched");
        assert_eq!(say(&season(3, 3), 3), ("All 3 watched".into(), vec![], true));
        assert_eq!(say(&season(1, 1), 1).0, "Watched");
        assert_eq!(say(&[], 0), ("None out yet".into(), vec![], false));
    }
}
