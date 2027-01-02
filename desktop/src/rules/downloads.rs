use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

use crate::server::downloads::{Better, Cache, Download, Engine, Piece, Queue, QueueState, Queued, Remove, Shift};
use crate::server::episodes::ShowFacts;
use crate::server::schedule::Held as Hold;

use super::activity::{
    Clock, SpeedUnit, capital, episode_count, grouped, joined, place_word, rounded, size, size_of, speed, time_left,
    total_speed, when,
};

const STILL_AFTER: i64 = 10_000;
const START_LOADED: i64 = 4 << 20;
const DISK_FULL_BELOW: i64 = 512 << 20;
const LONG_RUN: usize = 30;
const LONG_FAILED: usize = 3;
const RUN_STEP: usize = 50;
const SEARCH_FROM: usize = 7;
pub const ASK_OVER: usize = 5;
const UNDO_FOR: i64 = 10_000;
const NOW_HINT: &str = "Download now, alongside whatever is already downloading";

pub const PACES: [(i64, &str); 4] =
    [(1, "One at a time"), (2, "Up to 2 at a time"), (3, "Up to 3 at a time"), (5, "Up to 5 at a time")];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub key: String,
    pub download: Download,
    pub file: Option<i64>,
    pub after: String,
    pub wish: Option<Queued>,
    pub one_video: bool,
}

impl Deref for Row {
    type Target = Download;

    fn deref(&self) -> &Download {
        &self.download
    }
}

impl Row {
    pub fn hide_key(&self) -> String {
        format!("pc:{}", self.key)
    }

    pub fn piece(&self) -> Piece<'_> {
        match self.file {
            Some(file) => Piece::File(&self.info_hash, file),
            None => Piece::Whole(&self.info_hash),
        }
    }

    pub fn wish_state(&self) -> Option<QueueState> {
        self.wish.as_ref().map(|wish| wish.state)
    }

    pub fn finished(&self) -> bool {
        self.percent >= 100.
    }

    pub fn waits_for_engine(&self) -> bool {
        self.waiting && !self.finished() && self.wish_state() != Some(QueueState::Paused)
    }

    fn unanswered(&self) -> bool {
        !self.finished()
            && !self.paused
            && !self.checking
            && self.warning.is_empty()
            && self.after.is_empty()
            && self.mbps == 0.
            && self.peers == 0
    }

    fn first_episode(&self) -> i64 {
        self.episodes.first().map_or(0, |key| number(key))
    }

    fn heading(&self) -> &str {
        if self.title.is_empty() { &self.name } else { &self.title }
    }

    fn episode_words(&self) -> String {
        let numbers = if self.one_video { span(&self.episodes) } else { self.episode.clone() };
        when(!self.episodes.is_empty(), || format!("episode{} {numbers}", plural(self.episodes.len())))
    }

    fn together_words(&self) -> String {
        when(self.one_video, || match self.episodes.len() {
            2 => "Both in one video".into(),
            count => format!("All {count} in one video"),
        })
    }

    fn spoken(&self) -> String {
        joined([self.heading().to_string(), self.episode_words()], " ")
    }

    pub fn label(&self) -> String {
        if self.title.is_empty() { self.name.clone() } else { self.spoken() }
    }

    fn release_facts(&self) -> String {
        let codec = match (self.codec.as_str(), self.bit_depth) {
            ("H264", 10) => "H.264 10-bit",
            ("H264", _) => "H.264",
            (other, _) => other,
        };
        joined([self.resolution.clone(), self.group.clone(), codec.to_string()], " · ")
    }
}

pub fn span(keys: &[String]) -> String {
    let follow = |pair: &[String]| number(&pair[1]) == number(&pair[0]) + 1;
    match keys {
        [first, .., last] if number(first) > 0 && keys.windows(2).all(follow) => format!("{first}–{last}"),
        _ => keys.join(", "),
    }
}

fn without_part(title: &str) -> &str {
    let small = title.to_ascii_lowercase();
    let counts = |word: &str| {
        !word.is_empty()
            && (word.chars().all(|letter| letter.is_ascii_digit())
                || word.chars().all(|letter| "ivx".contains(letter))
                || ["one", "two", "three", "four"].contains(&word))
    };
    for (at, found) in small.match_indices("part") {
        let rest = &small[at + found.len()..];
        let word = rest.trim_start();
        let word = word.split(|letter: char| !letter.is_alphanumeric()).next().unwrap_or_default();
        let whole = !small[..at].ends_with(char::is_alphanumeric) && rest.starts_with(char::is_whitespace);
        if whole && counts(word) {
            let head = title[..at].trim_end();
            let head = head.trim_end_matches(['(', '[', ',', ':', '-', '–', ' ']);
            return if head.is_empty() { title } else { head };
        }
    }
    title
}

fn shared_title(titles: &[String]) -> String {
    if titles.iter().any(String::is_empty) {
        return titles.iter().find(|title| !title.is_empty()).cloned().unwrap_or_default();
    }
    let mut stems: Vec<&str> = Vec::new();
    for stem in titles.iter().map(|title| without_part(title)) {
        if !stems.contains(&stem) {
            stems.push(stem);
        }
    }
    stems.join(" + ")
}

fn plural(count: usize) -> &'static str {
    if count > 1 { "s" } else { "" }
}

fn number(key: &str) -> i64 {
    key.trim().parse().unwrap_or(0)
}

fn same_hash(one: &str, other: &str) -> bool {
    one.to_lowercase() == other.to_lowercase()
}

fn show_name(title: &str, anime_id: i64) -> String {
    if title.is_empty() { format!("Anime {anime_id}") } else { title.to_string() }
}

pub fn episodes_in<'a>(rows: impl IntoIterator<Item = &'a Row>) -> usize {
    rows.into_iter().map(|row| row.episodes.len().max(1)).sum()
}

pub fn size_in<'a>(rows: impl IntoIterator<Item = &'a Row>) -> i64 {
    rows.into_iter().map(|row| row.bytes_on_disk).fold(0, i64::saturating_add)
}

pub fn whole_percent(percent: f64) -> i64 {
    if percent >= 100. { 100 } else { rounded(percent).min(99) }
}

#[derive(Clone, Debug, Default)]
pub struct Growth {
    seen: BTreeMap<String, (i64, Option<i64>)>,
}

impl Growth {
    fn receiving(&mut self, key: &str, done: i64, now: i64) -> bool {
        let at = match self.seen.get(key) {
            None => (done > 0).then_some(now),
            Some((before, _)) if done > *before => Some(now),
            Some((_, at)) => *at,
        };
        self.seen.insert(key.to_string(), (done, at));
        at.is_some_and(|at| now - at < STILL_AFTER)
    }
}

pub fn episode_rows(items: &[Download], growth: &mut Growth, now: i64) -> Vec<Row> {
    items.iter().flat_map(|item| rows_of(item, growth, now)).collect()
}

fn rows_of(item: &Download, growth: &mut Growth, now: i64) -> Vec<Row> {
    let parts = &item.parts;
    let pack = parts.len() > 1 || (parts.len() == 1 && item.files > 1);
    let episodes = if pack { Vec::new() } else { item.episodes.clone() };
    let one = Download { parts: Vec::new(), episodes, ..item.clone() };
    let owned = |file: usize| {
        let mut row = one.clone();
        if let Some(part) = parts.get(file).filter(|part| part.anime_id != 0) {
            row.anime_id = part.anime_id;
            if !part.title.is_empty() {
                row.title = part.title.clone();
            }
            row.cover = part.cover.clone().or(row.cover);
        }
        row
    };
    if !pack {
        let one_video = parts.first().is_some_and(|part| !part.also.is_empty());
        return vec![Row { key: item.info_hash.clone(), download: owned(0), one_video, ..Row::default() }];
    }
    let mut order: Vec<usize> = (0..parts.len()).filter(|&at| !parts[at].complete && !parts[at].paused).collect();
    order.sort_by_key(|&at| parts[at].file_index);
    let lead = order.iter().position(|&at| Some(parts[at].file_index) == item.lead);
    if let Some(lead) = lead {
        order[..=lead].rotate_right(1);
    }
    let lead = lead.map(|_| order[0]);
    let mut rows = Vec::with_capacity(parts.len());
    for (at, part) in parts.iter().enumerate() {
        let key = format!("{}:{}", item.info_hash, part.file_index);
        let still = !growth.receiving(&key, part.done, now);
        let turn = order.iter().position(|&other| other == at).filter(|&turn| turn > 0);
        let before = turn.filter(|_| !item.paused && still).map(|turn| order[turn - 1]);
        let after = before.map(|before| parts[before].ep_key.clone()).unwrap_or_default();
        let quiet = part.paused || part.complete || before.is_some();
        let mut download = owned(at);
        download.episodes = std::iter::once(&part.ep_key).chain(&part.also).cloned().collect();
        download.episode = download.episodes.join(", ");
        download.total_bytes = part.size;
        download.bytes_on_disk = part.done;
        download.percent = match (part.complete, part.size > 0) {
            (true, _) => 100.,
            (false, true) => (part.done as f64 / part.size as f64 * 100.).min(99.9),
            (false, false) => 0.,
        };
        download.kept = part.kept;
        download.pinned = part.pinned;
        download.paused = item.paused || part.paused;
        if part.readied_until != 0 {
            download.readied_until = part.readied_until;
        }
        if quiet || lead.is_some_and(|lead| lead != at) {
            download.mbps = 0.;
        }
        if quiet {
            download.peers = 0;
        }
        let one_video = !part.also.is_empty();
        rows.push(Row { key, download, file: Some(part.file_index), after, wish: None, one_video });
    }
    rows
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Download(Row, Option<Queued>),
    Wish(Queued, Option<Row>),
}

impl Item {
    pub fn anime_id(&self) -> i64 {
        match self {
            Self::Download(row, _) => row.anime_id,
            Self::Wish(wish, _) => wish.anime_id,
        }
    }

    pub fn wish(&self) -> Option<&Queued> {
        match self {
            Self::Download(_, wish) => wish.as_ref(),
            Self::Wish(wish, _) => Some(wish),
        }
    }

    pub fn row(&self) -> Option<&Row> {
        match self {
            Self::Download(row, _) => Some(row),
            Self::Wish(_, got) => got.as_ref(),
        }
    }

    pub fn line_id(&self) -> Option<String> {
        self.wish().map(line_id)
    }

    fn face(&self) -> (&str, Option<&String>) {
        match self {
            Self::Download(row, _) => (&row.title, row.cover.as_ref()),
            Self::Wish(wish, _) => (&wish.title, wish.cover.as_ref()),
        }
    }

    fn names(&self) -> [&str; 2] {
        match self {
            Self::Download(row, _) => [&row.title, &row.name],
            Self::Wish(wish, _) => [&wish.title, &wish.release],
        }
    }

    fn pending(&self) -> bool {
        self.wish().is_some_and(|wish| wish.state == QueueState::Pending)
    }
}

pub fn line_id(wish: &Queued) -> String {
    format!("q-{}-{}", wish.anime_id, wish.ep_key)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sections {
    pub active: Vec<Row>,
    pub held: Vec<Row>,
    pub ahead: Vec<Row>,
    pub half: Vec<Row>,
    pub finished: Vec<Row>,
    pub searching: Vec<Queued>,
    pub waiting: Vec<Queued>,
    pub failed: Vec<Item>,
    pub line: Vec<Item>,
}

type Spot = (i64, String);

fn spots(row: &Row) -> impl Iterator<Item = Spot> + '_ {
    row.episodes.iter().map(|key| (row.anime_id, key.clone()))
}

fn spot(wish: &Queued) -> Spot {
    (wish.anime_id, wish.ep_key.clone())
}

fn other_release(row: &Row, wish: Option<&Queued>) -> bool {
    wish.is_some_and(|wish| !wish.info_hash.is_empty() && !same_hash(&wish.info_hash, &row.info_hash))
}

fn stopped(row: &Row) -> bool {
    !row.finished() && row.paused
}

fn absorbed(row: &Row) -> bool {
    stopped(row) && row.wish_state() == Some(QueueState::Failed)
}

fn superseded(row: &Row) -> bool {
    !row.finished() && row.wish_state() == Some(QueueState::Active) && other_release(row, row.wish.as_ref())
}

fn loaded_ahead(row: &Row) -> bool {
    row.readied_until != 0 && row.wish.is_none() && stopped(row)
}

fn half(row: &Row) -> bool {
    row.anime_id == 0 && row.episodes.is_empty() && stopped(row) && !loaded_ahead(row)
}

impl Sections {
    pub fn sort(rows: Vec<Row>, queue: &[Queued], hidden: &BTreeSet<String>) -> Self {
        let (gone, mut rows): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|row| hidden.contains(&row.hide_key()));
        let leaving = |wish: &Queued| {
            gone.iter().any(|row| {
                spots(row).any(|at| at == spot(wish))
                    && (wish.info_hash.is_empty() || same_hash(&wish.info_hash, &row.info_hash))
            })
        };
        let queued: Vec<&Queued> = queue.iter().filter(|wish| !leaving(wish)).collect();
        let wishes: BTreeMap<Spot, &Queued> = queued.iter().map(|wish| (spot(wish), *wish)).collect();
        for row in &mut rows {
            let wish = spots(row).find_map(|at| wishes.get(&at).map(|wish| (*wish).clone()));
            row.wish = wish;
        }
        let covers = |row: &Row| {
            let done = row.finished();
            spots(row).filter(|at| !done || !other_release(row, wishes.get(at).copied())).collect::<Vec<_>>()
        };
        let started: BTreeSet<Spot> =
            rows.iter().filter(|row| !superseded(row) && !absorbed(row)).flat_map(covers).collect();
        let on_disk: BTreeSet<Spot> = rows.iter().filter(|row| row.finished()).flat_map(covers).collect();
        let unstarted = |wish: &Queued| !started.contains(&spot(wish));
        let of = |states: &[QueueState]| {
            let picked = queued.iter().filter(|wish| states.contains(&wish.state) && unstarted(wish));
            picked.map(|wish| (*wish).clone()).collect::<Vec<_>>()
        };
        let failed = queued.iter().filter(|wish| wish.state == QueueState::Failed).filter_map(|wish| {
            let at = spot(wish);
            let got = rows.iter().find(|row| absorbed(row) && row.wish.as_ref().map(spot) == Some(at.clone())).cloned();
            (got.is_some() || !on_disk.contains(&at)).then(|| Item::Wish((*wish).clone(), got))
        });
        let mut sections = Self {
            searching: of(&[QueueState::Active]),
            waiting: of(&[QueueState::Pending, QueueState::Paused]),
            failed: failed.collect(),
            ..Self::default()
        };
        for row in &rows {
            if row.finished() {
                sections.finished.push(row.clone());
            } else if superseded(row) || absorbed(row) {
                continue;
            } else if !row.paused {
                sections.active.push(row.clone());
            } else if loaded_ahead(row) {
                sections.ahead.push(row.clone());
            } else if half(row) {
                sections.half.push(row.clone());
            } else {
                sections.held.push(row.clone());
            }
        }
        sections.line = in_line(&sections.held, &queued, unstarted);
        sections
    }

    pub fn busy(&self) -> bool {
        !self.active.is_empty() || !self.searching.is_empty()
    }

    pub fn can_pause(&self) -> bool {
        self.busy() || !self.held.is_empty() || !self.waiting.is_empty()
    }
}

fn in_line(held: &[Row], queued: &[&Queued], unstarted: impl Fn(&Queued) -> bool) -> Vec<Item> {
    let interrupted = |row: &Row| row.waiting && row.wish_state() == Some(QueueState::Active);
    let mut placed: Vec<bool> = held.iter().map(interrupted).collect();
    let first = held.iter().filter(|row| interrupted(row));
    let mut line: Vec<Item> = first.map(|row| Item::Download(row.clone(), None)).collect();
    let mut by_spot: BTreeMap<Spot, Vec<usize>> = BTreeMap::new();
    for (at, row) in held.iter().enumerate() {
        for spot in spots(row) {
            by_spot.entry(spot).or_default().push(at);
        }
    }
    for wish in queued {
        if !matches!(wish.state, QueueState::Pending | QueueState::Paused) {
            continue;
        }
        let same = by_spot.get(&spot(wish)).and_then(|same| same.iter().find(|&&at| !placed[at]).copied());
        if let Some(at) = same {
            placed[at] = true;
            line.push(Item::Download(held[at].clone(), Some((*wish).clone())));
        } else if unstarted(wish) {
            line.push(Item::Wish((*wish).clone(), None));
        }
    }
    let rest = held.iter().zip(&placed).filter(|(_, placed)| !**placed);
    line.extend(rest.map(|(row, _)| Item::Download(row.clone(), None)));
    line
}

pub fn visible_items<'a>(items: &'a [Download], hidden: &BTreeSet<String>) -> Vec<&'a Download> {
    items.iter().filter(|item| !hidden.contains(&format!("pc:{}", item.info_hash))).collect()
}

pub fn all_stopped(queue: &Queue) -> bool {
    queue.paused || queue.short.is_some() || queue.watching || queue.mobile
}

pub fn retry_note(wish: Option<&Queued>, stopped: bool, clock: Clock) -> String {
    match wish {
        Some(wish) if wish.retry_at != 0 && wish.state == QueueState::Pending => {
            if stopped {
                "tries again once downloads carry on".into()
            } else if wish.retry_at <= clock.now {
                "tries again when a download slot frees up".into()
            } else {
                format!("tries again at {}", clock.time(wish.retry_at))
            }
        }
        _ => String::new(),
    }
}

pub fn readied_note(until: i64, loaded: i64, clock: Clock) -> String {
    let gone = if until <= clock.now { "soon".into() } else { format!("at {}", clock.time(until)) };
    let start = if loaded >= START_LOADED { "starts at once" } else { "its start has not loaded yet" };
    format!("{start} · removed {gone} if not watched")
}

pub fn engine_words(engine: &Engine, paused: bool) -> String {
    let (what, then) = if engine.adapter.is_empty() {
        ("The download engine is starting or not answering.".into(), "Downloads carry on once it's ready.")
    } else {
        (format!("Waiting for {} to connect.", engine.adapter), "Downloads carry on by themselves.")
    };
    if paused { what } else { format!("{what} {then}") }
}

pub const USE_MOBILE: &str = "Use mobile data";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Engine,
    NoRoom,
    Paused,
    Watching,
    Mobile,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub text: String,
    pub brief: String,
    pub buttons: Vec<&'static str>,
}

pub fn notices(engine: Option<&Engine>, queue: &Queue, sections: &Sections, host: bool) -> Vec<Notice> {
    let mut notices = Vec::new();
    if let Some(engine) = engine {
        let text = engine_words(engine, queue.paused);
        let buttons = if host && !engine.adapter.is_empty() { vec!["Network setting"] } else { Vec::new() };
        notices.push(Notice { kind: NoticeKind::Engine, brief: text.clone(), text, buttons });
    }
    let going = !queue.paused && engine.is_none();
    if let Some(short) = queue.short.as_ref().filter(|_| going) {
        let place = if host { crate::here::drive(&short.drive) } else { "the PC" };
        let (free, needed) = (size(short.free_bytes), size(short.need_bytes));
        let brief = format!("Downloads wait for room: {place} has {free} free, and they need {needed}.");
        let text = format!("{brief} They carry on once there's space.");
        notices.push(Notice { kind: NoticeKind::NoRoom, text, brief, buttons: vec!["Free space"] });
    }
    if queue.paused {
        let text = "Downloads are paused. Nothing starts until you resume.".to_string();
        notices.push(Notice {
            kind: NoticeKind::Paused,
            text,
            brief: "Paused".into(),
            buttons: vec!["Resume downloads"],
        });
    }
    if queue.mobile && !queue.paused && !(sections.line.is_empty() && sections.held.is_empty()) {
        let brief = "Downloads wait for Wi-Fi".to_string();
        let text = format!("{brief}, so they don't use your mobile data.");
        let buttons = if host { vec![USE_MOBILE] } else { Vec::new() };
        notices.push(Notice { kind: NoticeKind::Mobile, text, brief: format!("{brief}."), buttons });
    }
    if going && queue.watching && sections.line.iter().any(Item::pending) {
        let brief = "Waiting until the episode being watched has downloaded".to_string();
        let text = format!("{brief}, so it gets the whole connection.");
        let buttons = vec!["Change", "Download anyway"];
        notices.push(Notice { kind: NoticeKind::Watching, text, brief: format!("{brief}."), buttons });
    }
    notices
}

pub fn pause_all_hint(paused: bool) -> (&'static str, &'static str) {
    if paused {
        ("Resume downloads", "Start downloading again")
    } else {
        ("Pause all", "Stop every download. Pausing a single one lets the next in line start.")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Recent,
    Size,
    Name,
}

impl Sort {
    pub const ALL: [Self; 3] = [Self::Recent, Self::Size, Self::Name];

    pub fn word(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Size => "size",
            Self::Name => "name",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Size => "Size",
            Self::Name => "Name",
        }
    }

    pub fn from_word(word: &str) -> Self {
        Self::ALL.into_iter().find(|sort| sort.word() == word).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weight {
    pub recent: i64,
    pub size: i64,
    pub name: String,
}

pub fn sort_shelf<T>(items: Vec<T>, sort: Sort, weigh: impl Fn(&T) -> Weight) -> Vec<T> {
    let mut keyed: Vec<(Weight, T)> = items.into_iter().map(|item| (weigh(&item), item)).collect();
    keyed.sort_by(|(one, _), (other, _)| match sort {
        Sort::Recent => other.recent.cmp(&one.recent),
        Sort::Size => other.size.cmp(&one.size),
        Sort::Name => by_name(&one.name, &other.name),
    });
    keyed.into_iter().map(|(_, item)| item).collect()
}

const SIGNS: &str = "_-・,、;:!！?？.…。·'\"()[]{}「」@*/\\&#%†‡•`^°©®+÷×<=>|~～★☆♥♪$£€";

fn plain_letter(letter: char) -> (char, u8) {
    let plain = match letter {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' => 'd',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ī' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' => 's',
        'ť' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        'ァ'..='ヶ' => char::from_u32(letter as u32 - 0x60).unwrap_or(letter),
        '’' | '‘' => '\'',
        '“' | '”' => '"',
        '–' | '—' => '-',
        same => return (same, 0),
    };
    (plain, 1)
}

fn letter_rank(letter: char) -> (u8, u32) {
    if let Some(at) = SIGNS.chars().position(|sign| sign == letter) {
        return (1, at as u32);
    }
    match letter {
        _ if letter.is_whitespace() => (0, 0),
        'ー' => (2, u32::MAX),
        '0'..='9' => (3, letter as u32),
        _ if letter.is_alphanumeric() => (4, letter as u32),
        _ => (2, letter as u32),
    }
}

pub fn by_name(one: &str, other: &str) -> Ordering {
    let small = [one.to_lowercase(), other.to_lowercase()];
    let ranks = |at: usize| small[at].chars().map(|c| letter_rank(plain_letter(c).0)).collect::<Vec<_>>();
    let marks = |at: usize| small[at].chars().map(|c| (plain_letter(c).1, c)).collect::<Vec<_>>();
    let capitals = |text: &str| text.chars().map(char::is_uppercase).collect::<Vec<_>>();
    ranks(0).cmp(&ranks(1)).then_with(|| marks(0).cmp(&marks(1))).then_with(|| capitals(one).cmp(&capitals(other)))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub item: Item,
    pub position: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub key: String,
    pub waiting: bool,
    pub anime_id: i64,
    pub title: String,
    pub cover: Option<String>,
    pub entries: Vec<Entry>,
}

impl Run {
    fn fold_key(&self, entry: &Entry) -> String {
        let section = if self.waiting { "waiting" } else { "failed" };
        match &entry.item {
            Item::Wish(wish, _) => format!("{section}:{}-{}", wish.anime_id, wish.ep_key),
            Item::Download(row, _) => {
                format!("{section}:{}-{}", row.anime_id, row.episodes.first().unwrap_or(&row.key))
            }
        }
    }

    pub fn removable(&self) -> Vec<&Entry> {
        let playing = |entry: &Entry| matches!(&entry.item, Item::Download(row, _) if row.pinned);
        self.entries.iter().filter(|entry| !playing(entry)).collect()
    }

    pub fn numbers(&self) -> Vec<i64> {
        self.entries.iter().filter_map(|entry| entry.item.wish()).map(|wish| wish.episode).collect()
    }

    pub fn reason(&self) -> Option<String> {
        if self.waiting {
            return None;
        }
        let mut words = self.entries.iter().map(|entry| {
            let wish = entry.item.wish()?;
            let own = format!(" for episode {}", wish.episode);
            Some(wish.error.as_deref()?.replacen(&own, "", 1))
        });
        let first = words.next()??;
        (!first.is_empty() && words.all(|other| other.as_ref() == Some(&first))).then_some(first)
    }

    pub fn headline(&self) -> Option<String> {
        if self.waiting {
            return None;
        }
        let mut reasons: Vec<(String, usize)> = Vec::new();
        for wish in self.entries.iter().filter_map(|entry| entry.item.wish()) {
            let words = bare_reason(wish);
            match reasons.iter_mut().find(|(known, _)| *known == words) {
                Some((_, count)) => *count += 1,
                None => reasons.push((words, 1)),
            }
        }
        reasons.retain(|(words, _)| !words.is_empty());
        let most = reasons.iter().map(|(_, count)| *count).max()?;
        let first = reasons.iter().find(|(_, count)| *count == most)?.0.clone();
        Some(match reasons.len() - 1 {
            0 => first,
            1 => format!("{first} · 1 other reason"),
            others => format!("{first} · {others} other reasons"),
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Show {
    pub anime_id: i64,
    pub kept: bool,
    pub title: String,
    pub cover: Option<String>,
    pub rows: Vec<Row>,
}

impl Show {
    pub fn key(&self) -> String {
        show_key(self.kept, self.anime_id)
    }

    pub fn all_kept(&self) -> bool {
        self.rows.iter().all(|row| row.kept)
    }

    pub fn to_keep(&self) -> Vec<Row> {
        let all = self.all_kept();
        self.rows.iter().filter(|row| row.kept == all).cloned().collect()
    }
}

pub fn show_key(kept: bool, anime_id: i64) -> String {
    format!("{}-{anime_id}", if kept { "kept" } else { "passing" })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    Downloading,
    Waiting,
    Held,
    Ahead,
    Failed,
    Half,
    Better,
    Kept,
    NotKept,
}

impl GroupKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Downloading => "Downloading",
            Self::Waiting => "Waiting",
            Self::Held => "Held for a better release",
            Self::Ahead => "Loaded ahead",
            Self::Failed => "Failed",
            Self::Half => "Half downloads",
            Self::Better => "Better copies",
            Self::Kept => "Kept",
            Self::NotKept => "Not kept",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub kind: GroupKind,
    pub meta: String,
    pub note: &'static str,
    pub pace: bool,
    pub retry: bool,
    pub change: bool,
}

impl Group {
    fn of(kind: GroupKind) -> Self {
        Self { kind, meta: String::new(), note: "", pace: false, retry: false, change: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Group(Group),
    Tools,
    Entry(Entry),
    Run(Run),
    Show(Show),
    Hold(Hold),
    Offer(Better),
}

impl Block {
    fn names(&self) -> Vec<&str> {
        match self {
            Self::Group(_) | Self::Tools => Vec::new(),
            Self::Entry(entry) => entry.item.names().into(),
            Self::Run(run) => {
                let inside = run.entries.iter().flat_map(|entry| entry.item.names());
                std::iter::once(run.title.as_str()).chain(inside).collect()
            }
            Self::Show(show) => {
                let inside = show.rows.iter().map(|row| row.name.as_str());
                std::iter::once(show.title.as_str()).chain(inside).collect()
            }
            Self::Hold(hold) => vec![&hold.title],
            Self::Offer(offer) => vec![&offer.title],
        }
    }

    fn matches(&self, words: &str) -> bool {
        self.names().iter().any(|name| name.to_lowercase().contains(words))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tidy {
    pub mode: Remove,
    pub kept_too: bool,
}

impl Tidy {
    pub fn new(mode: &str, downloads_too: &str) -> Self {
        let mode = if mode.is_empty() { Remove::Never } else { Remove::from(mode) };
        Self { mode, kept_too: mode != Remove::Never && downloads_too == "true" }
    }

    pub fn note(self) -> &'static str {
        match self.mode {
            Remove::Now => "Deleted right after watching",
            Remove::KeepTwo => "Deleted once two more are watched, or when the room is full",
            _ => "Cleared when the room is full",
        }
    }
}

pub struct View<'a> {
    pub items: &'a [Download],
    pub sections: &'a Sections,
    pub holds: &'a [Hold],
    pub offers: &'a [Better],
    pub order: Option<&'a [String]>,
    pub search: &'a str,
    pub sort: Sort,
    pub at_once: usize,
    pub tidy: Tidy,
}

impl View<'_> {
    pub fn line(&self) -> Vec<Item> {
        let line = self.sections.line.clone();
        let Some(order) = self.order else { return line };
        let place = |id: String| order.iter().position(|other| *other == id);
        let mut ranked: Vec<(usize, Item)> = line
            .into_iter()
            .enumerate()
            .map(|(at, item)| (item.line_id().and_then(place).unwrap_or(order.len() + at), item))
            .collect();
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked.into_iter().map(|(_, item)| item).collect()
    }

    pub fn has_search(&self) -> bool {
        let sections = self.sections;
        let rows = [&sections.active, &sections.ahead, &sections.finished].into_iter().flatten();
        let items = sections.failed.iter().chain(&sections.line).map(Item::anime_id);
        let searching = sections.searching.iter().map(|wish| wish.anime_id);
        let shows: BTreeSet<i64> = rows.map(|row| row.anime_id).chain(searching).chain(items).collect();
        !self.search.is_empty() || shows.len() >= SEARCH_FROM
    }

    pub fn blocks(&self) -> Vec<Block> {
        let sections = self.sections;
        let line = self.line();
        let entry = |item: Item| Block::Entry(Entry { item, position: None });
        let download = |row: &Row| entry(Item::Download(row.clone(), None));
        let mut blocks = Vec::new();
        if sections.busy() {
            let taking = |row: &&Row| row.wish_state() == Some(QueueState::Active);
            let running = sections.active.iter().filter(taking).count() + sections.searching.len();
            let extra = running.saturating_sub(self.at_once);
            let meta = when(extra > 0, || format!("plus {extra} alongside"));
            blocks.push(Block::Group(Group { meta, pace: true, ..Group::of(GroupKind::Downloading) }));
        }
        blocks.extend(sections.searching.iter().map(|wish| entry(Item::Wish(wish.clone(), None))));
        blocks.extend(sections.active.iter().map(download));
        if !line.is_empty() {
            let group = Group::of(GroupKind::Waiting);
            blocks.push(Block::Group(Group { meta: line.len().to_string(), pace: !sections.busy(), ..group }));
        }
        let placed = line.into_iter().enumerate();
        blocks.extend(in_runs(placed.map(|(at, item)| Entry { item, position: Some(at + 1) }).collect(), true));
        if !self.holds.is_empty() {
            blocks.push(Block::Group(Group { meta: self.holds.len().to_string(), ..Group::of(GroupKind::Held) }));
        }
        blocks.extend(self.holds.iter().cloned().map(Block::Hold));
        if !sections.ahead.is_empty() {
            blocks.push(Block::Group(Group {
                meta: sections.ahead.len().to_string(),
                note: "Next episodes with their start loaded, so they play at once.",
                ..Group::of(GroupKind::Ahead)
            }));
        }
        blocks.extend(sections.ahead.iter().map(download));
        if !sections.failed.is_empty() {
            let count = sections.failed.len();
            let meta = when(count > 1, || count.to_string());
            blocks.push(Block::Group(Group { meta, retry: count > 1, ..Group::of(GroupKind::Failed) }));
        }
        let failed = sections.failed.iter().cloned();
        blocks.extend(in_runs(failed.map(|item| Entry { item, position: None }).collect(), false));
        if !sections.half.is_empty() {
            blocks.push(Block::Group(Group {
                meta: size(size_in(&sections.half)),
                note: "They belong to no episode, so they can't be played. Remove them to free the space.",
                ..Group::of(GroupKind::Half)
            }));
        }
        blocks.extend(sections.half.iter().map(download));
        if !self.offers.is_empty() {
            let meta = "SeaDex's best for what you kept".to_string();
            blocks.push(Block::Group(Group { meta, ..Group::of(GroupKind::Better) }));
        }
        blocks.extend(self.offers.iter().cloned().map(Block::Offer));
        if !sections.finished.is_empty() {
            blocks.push(Block::Tools);
        }
        self.shelf(true, &mut blocks);
        self.shelf(false, &mut blocks);
        let words = self.search.trim().to_lowercase();
        if words.is_empty() { blocks } else { found(blocks, &words) }
    }

    fn shelf(&self, kept: bool, blocks: &mut Vec<Block>) {
        let rows: Vec<Row> = self.sections.finished.iter().filter(|row| row.kept == kept).cloned().collect();
        if rows.is_empty() {
            return;
        }
        let too = self.tidy.kept_too;
        let (kind, note) = match (kept, too) {
            (false, _) => (GroupKind::NotKept, self.tidy.note()),
            (true, true) => (GroupKind::Kept, "Kept episodes are deleted too, once watched."),
            (true, false) => (GroupKind::Kept, "They stay until you remove them."),
        };
        let meta = format!("{} · {}", episode_count(episodes_in(&rows)), size(size_in(&rows)));
        blocks.push(Block::Group(Group { meta, note, change: kept && too, ..Group::of(kind) }));
        let places: BTreeMap<&str, i64> = self.items.iter().map(|item| item.info_hash.as_str()).zip(0..).collect();
        let place = |row: &Row| places.get(row.info_hash.as_str()).copied().unwrap_or(0);
        blocks.extend(sort_shelf(by_show(rows, kept), self.sort, |block| match block {
            Block::Show(show) => Weight {
                recent: -show.rows.iter().map(place).min().unwrap_or(0),
                size: size_in(&show.rows),
                name: show.title.to_lowercase(),
            },
            Block::Entry(Entry { item: Item::Download(row, _), .. }) => {
                Weight { recent: -place(row), size: row.bytes_on_disk, name: row.heading().to_lowercase() }
            }
            _ => Weight::default(),
        }));
    }
}

fn found(blocks: Vec<Block>, words: &str) -> Vec<Block> {
    let mut above = Vec::new();
    let mut found = Vec::new();
    for block in blocks {
        match block {
            Block::Tools => above = vec![Block::Tools],
            Block::Group(group) => {
                above.retain(|block| matches!(block, Block::Tools));
                above.push(Block::Group(Group::of(group.kind)));
            }
            other if other.matches(words) => {
                found.append(&mut above);
                found.push(other);
            }
            _ => {}
        }
    }
    found
}

fn in_runs(entries: Vec<Entry>, waiting: bool) -> Vec<Block> {
    let mut runs: Vec<Vec<Entry>> = Vec::new();
    for entry in entries {
        let id = entry.item.anime_id();
        match runs.last_mut() {
            Some(last) if id != 0 && last[0].item.anime_id() == id => last.push(entry),
            _ => runs.push(vec![entry]),
        }
    }
    let mut seen: BTreeMap<i64, usize> = BTreeMap::new();
    let mut blocks = Vec::new();
    for entries in runs {
        let anime_id = entries[0].item.anime_id();
        if anime_id == 0 || entries.len() < 2 {
            blocks.extend(entries.into_iter().map(Block::Entry));
            continue;
        }
        let nth = seen.entry(anime_id).or_default();
        *nth += 1;
        let key = format!("{}-{anime_id}-{nth}", if waiting { "waiting" } else { "failed" });
        let (title, cover) = entries[0].item.face();
        let (title, cover) = (title.to_string(), cover.cloned());
        blocks.push(Block::Run(Run { key, waiting, anime_id, title, cover, entries }));
    }
    blocks
}

fn by_show(rows: Vec<Row>, kept: bool) -> Vec<Block> {
    let mut counts: BTreeMap<i64, usize> = BTreeMap::new();
    for row in &rows {
        *counts.entry(row.anime_id).or_default() += 1;
    }
    let mut places: BTreeMap<i64, usize> = BTreeMap::new();
    let mut blocks: Vec<Block> = Vec::new();
    for row in rows {
        let id = row.anime_id;
        if id == 0 || counts.get(&id).is_none_or(|count| *count < 2) {
            blocks.push(Block::Entry(Entry { item: Item::Download(row, None), position: None }));
            continue;
        }
        if let Some(Block::Show(show)) = places.get(&id).and_then(|at| blocks.get_mut(*at)) {
            show.rows.push(row);
            continue;
        }
        places.insert(id, blocks.len());
        let (title, cover) = (row.title.clone(), row.cover.clone());
        blocks.push(Block::Show(Show { anime_id: id, kept, title, cover, rows: vec![row] }));
    }
    for block in &mut blocks {
        if let Block::Show(show) = block {
            show.rows.sort_by_key(Row::first_episode);
        }
    }
    blocks
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folds {
    shut: BTreeMap<String, bool>,
    shown: BTreeMap<String, usize>,
}

impl Folds {
    pub fn folded(&self, run: &Run) -> bool {
        let own: Vec<Option<bool>> =
            run.entries.iter().map(|entry| self.shut.get(&run.fold_key(entry)).copied()).collect();
        let long = if run.waiting { LONG_RUN } else { LONG_FAILED };
        own.iter().all(|shut| *shut == Some(true)) || (own.len() > long && !own.contains(&Some(false)))
    }

    pub fn toggle(&mut self, run: &Run, blocks: &[Block]) {
        let shut = self.folded(run);
        let runs = blocks.iter().filter_map(|block| if let Block::Run(run) = block { Some(run) } else { None });
        let here: BTreeSet<String> = runs.flat_map(|run| run.entries.iter().map(|entry| run.fold_key(entry))).collect();
        self.shut.retain(|key, _| here.contains(key));
        self.shut.extend(run.entries.iter().map(|entry| (run.fold_key(entry), !shut)));
    }

    pub fn shown<'a>(&self, run: &'a Run) -> &'a [Entry] {
        let most = self.shown.get(&run.key).copied().unwrap_or(RUN_STEP);
        &run.entries[..most.min(run.entries.len())]
    }

    pub fn show_more(&mut self, run: &Run) {
        let next = self.shown(run).len() + RUN_STEP;
        self.shown.insert(run.key.clone(), next);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub anime_id: i64,
    pub ep_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drop {
    pub order: Vec<String>,
    pub from: Place,
    pub shift: Shift,
    pub target: Place,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    PickedUp,
    Over,
    PutDown,
    Cancelled,
}

struct Stop {
    id: String,
    place: usize,
    name: String,
    at: Place,
}

pub struct Lane {
    pub spots: Vec<String>,
    stops: Vec<Stop>,
    runs: BTreeMap<String, Vec<String>>,
}

fn moved(ids: &[String], from: usize, to: usize) -> Vec<String> {
    let mut ids = ids.to_vec();
    if from < ids.len() {
        let id = ids.remove(from);
        ids.insert(to.min(ids.len()), id);
    }
    ids
}

impl Lane {
    pub fn new(line: &[Item], blocks: &[Block], folds: &Folds) -> Self {
        let mut stops = Vec::new();
        for (at, item) in line.iter().enumerate() {
            let Some(wish) = item.wish() else { continue };
            let title = if wish.title.is_empty() { "The show" } else { &wish.title };
            stops.push(Stop {
                id: line_id(wish),
                place: at + 1,
                name: format!("{title} episode {}", wish.episode),
                at: Place { anime_id: wish.anime_id, ep_key: wish.ep_key.clone() },
            });
        }
        let ids = |entries: &[Entry]| entries.iter().filter_map(|entry| entry.item.line_id()).collect::<Vec<_>>();
        let mut lane = Self { spots: Vec::new(), stops, runs: BTreeMap::new() };
        for block in blocks {
            match block {
                Block::Entry(entry) if entry.position.is_some() => lane.spots.extend(entry.item.line_id()),
                Block::Run(run) if run.waiting && folds.folded(run) => {
                    let inside = ids(&run.entries);
                    if !inside.is_empty() {
                        lane.spots.push(run.key.clone());
                        lane.runs.insert(run.key.clone(), inside);
                    }
                }
                Block::Run(run) if run.waiting => lane.spots.extend(ids(folds.shown(run))),
                _ => {}
            }
        }
        lane
    }

    fn ids(&self) -> Vec<String> {
        self.stops.iter().map(|stop| stop.id.clone()).collect()
    }

    fn index(&self, id: &str) -> Option<usize> {
        self.stops.iter().position(|stop| stop.id == id)
    }

    fn landing(&self, dragged: &str, over: &str) -> (bool, String) {
        let alone = [over.to_string()];
        let onto = self.runs.get(over).map_or(&alone[..], Vec::as_slice);
        let first = onto.first().map_or(over, String::as_str);
        let after = self.index(first) > self.index(dragged);
        let target = if after { onto.last().map_or(over, String::as_str) } else { first };
        (after, target.to_string())
    }

    pub fn drop(&self, dragged: &str, over: &str) -> Option<Drop> {
        if dragged == over {
            return None;
        }
        let from = self.index(dragged)?;
        let (after, target) = self.landing(dragged, over);
        let to = self.index(&target)?;
        Some(Drop {
            order: moved(&self.ids(), from, to),
            from: self.stops[from].at.clone(),
            shift: if after { Shift::After } else { Shift::Before },
            target: self.stops[to].at.clone(),
        })
    }

    pub fn step(&self, anime_id: i64, ep_key: &str, shift: Shift) -> Option<Vec<String>> {
        let from = self.index(&format!("q-{anime_id}-{ep_key}"))?;
        let to = match shift {
            Shift::Up => from.checked_sub(1)?,
            Shift::Down => from + 1,
            Shift::Bottom => self.stops.len() - 1,
            _ => return None,
        };
        (to < self.stops.len()).then(|| moved(&self.ids(), from, to))
    }

    pub fn spoken(&self, moment: Moment, dragged: &str, over: &str) -> String {
        let (_, target) = self.landing(dragged, over);
        let name = self.index(dragged).map_or("The episode", |at| &self.stops[at].name);
        let place = place_word(self.index(&target).map_or(0, |at| self.stops[at].place));
        match moment {
            Moment::PickedUp => format!("Picked up {name}, {place} in line."),
            Moment::Over => format!("{name}, now {place} in line."),
            Moment::PutDown => format!("{name} put down, {place} in line."),
            Moment::Cancelled => format!("{name} not moved, {place} in line."),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dropped {
    order: Option<Vec<String>>,
    count: u64,
}

impl Dropped {
    pub fn order(&self) -> Option<&[String]> {
        self.order.as_deref()
    }

    pub fn put(&mut self, order: Vec<String>) -> u64 {
        self.order = Some(order);
        self.count += 1;
        self.count
    }

    pub fn read_again(&mut self, count: u64) {
        if self.count == count {
            self.order = None;
        }
    }
}

pub fn next_up(line: &[Item], now: i64) -> Option<&Queued> {
    line.iter().filter(|item| item.pending()).filter_map(Item::wish).find(|wish| wish.retry_at <= now)
}

pub fn line_length(line: &[Item]) -> usize {
    let holds = |item: &Item| item.wish().is_some() || item.row().is_some_and(|row| row.wish.is_some());
    line.iter().rposition(holds).map_or(0, |last| last + 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDevice {
    No,
    Saving,
    Saved,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedHere {
    pub saved: BTreeSet<(i64, i64)>,
    pub saving: BTreeSet<(i64, i64)>,
}

impl SavedHere {
    fn state(&self, row: &Row) -> OnDevice {
        let mut keys = row.episodes.iter().map(|key| (row.anime_id, number(key)));
        if !row.episodes.is_empty() && keys.clone().all(|key| self.saved.contains(&key)) {
            return OnDevice::Saved;
        }
        if keys.any(|key| self.saving.contains(&key)) { OnDevice::Saving } else { OnDevice::No }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub number: i64,
    pub loading: bool,
    pub stills: bool,
    pub still: Option<String>,
    pub title: String,
    pub hidden: bool,
    pub spoiler: bool,
    pub watched: bool,
    pub percent: f64,
}

#[derive(Clone, Copy)]
pub struct Scene<'a> {
    pub clock: Clock<'a>,
    pub unit: SpeedUnit,
    pub host: bool,
    pub saved: Option<&'a SavedHere>,
    pub kept_too: bool,
    pub stopped: bool,
    pub searching: bool,
    pub queue: &'a [Queued],
    pub line: &'a [Item],
    pub facts: Option<&'a BTreeMap<String, ShowFacts>>,
    pub facts_old: bool,
    pub revealed: &'a dyn Fn(i64, i64) -> bool,
}

impl Scene<'_> {
    pub fn look(&self, anime_id: i64, ep_key: &str) -> Option<Look> {
        if anime_id == 0 || ep_key.is_empty() {
            return None;
        }
        let show = self.facts.and_then(|facts| facts.get(&anime_id.to_string()));
        let fact = show.and_then(|show| show.episodes.get(ep_key));
        let mut look = Look {
            number: fact.map_or_else(|| number(ep_key), |fact| fact.number),
            loading: self.facts.is_none() || (self.facts_old && show.is_none()),
            stills: show.is_some_and(|show| show.stills),
            ..Look::default()
        };
        if let Some(fact) = fact {
            let named = |title: &Option<String>| title.clone().filter(|title| !title.is_empty());
            let title = named(&fact.title_en).or_else(|| named(&fact.title_ja)).unwrap_or_default();
            look.still = fact.still.clone().filter(|still| !still.is_empty());
            look.spoiler = fact.spoiler && (!title.is_empty() || look.still.is_some());
            look.hidden = look.spoiler && !(self.revealed)(anime_id, look.number);
            look.title = if look.hidden { String::new() } else { title };
            look.watched = fact.watched;
            if fact.position != 0. && fact.duration != 0. && !fact.watched {
                look.percent = fact.position / fact.duration * 100.;
            }
        }
        Some(look)
    }

    fn row_look(&self, row: &Row) -> Option<Look> {
        match row.episodes.as_slice() {
            [only] => self.look(row.anime_id, only),
            all if row.one_video => {
                let looks: Vec<Look> = all.iter().filter_map(|key| self.look(row.anime_id, key)).collect();
                let first = looks.first()?;
                let titles: Vec<String> = looks.iter().map(|look| look.title.clone()).collect();
                Some(Look {
                    title: if first.hidden { String::new() } else { shared_title(&titles) },
                    watched: looks.iter().all(|look| look.watched),
                    percent: looks.iter().map(|look| look.percent).find(|percent| *percent > 0.).unwrap_or_default(),
                    ..first.clone()
                })
            }
            _ => None,
        }
    }

    fn watched_in(&self, row: &Row) -> usize {
        let seen = |key: &&String| self.look(row.anime_id, key).is_some_and(|look| look.watched);
        row.episodes.iter().filter(seen).count()
    }

    fn starts_with(&self, row: &Row) -> String {
        let fresh = |key: &&String| !self.look(row.anime_id, key).is_some_and(|look| look.watched);
        let first = row.episodes.iter().find(|key| row.one_video && fresh(key));
        first.or(row.episodes.first()).cloned().unwrap_or_default()
    }

    fn on_device(&self, row: &Row) -> OnDevice {
        self.saved.map_or(OnDevice::No, |saved| saved.state(row))
    }

    fn changing_to(&self, row: &Row) -> String {
        let other = |wish: &&Queued| {
            wish.anime_id == row.anime_id
                && row.episodes.contains(&wish.ep_key)
                && !wish.release.is_empty()
                && wish.state != QueueState::Failed
                && !same_hash(&wish.info_hash, &row.info_hash)
        };
        self.queue.iter().find(other).map(|wish| wish.release.clone()).unwrap_or_default()
    }

    fn is_next(&self, wish: &Queued) -> bool {
        next_up(self.line, self.clock.now).is_some_and(|next| spot(next) == spot(wish))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Play,
    ShowInFolder,
    ChangeRelease,
    SaveHere,
    OpenSaved,
    ShowTitle,
    HideTitle,
    DownloadNow,
    MoveToTop,
    MoveUp,
    MoveDown,
    MoveToBottom,
    Pause,
    Resume,
    Keep,
    StopKeeping,
    Remove,
    LeaveQueue,
    TryAgain,
    TakeBest,
    Replace,
    DontOffer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub act: Act,
    pub label: String,
    pub hint: String,
    pub disabled: bool,
    pub divider: bool,
    pub asks: String,
    pub note: String,
}

impl Choice {
    fn new(act: Act, label: impl Into<String>) -> Self {
        let (hint, asks, note) = Default::default();
        Self { act, label: label.into(), hint, disabled: false, divider: false, asks, note }
    }

    fn hint(self, hint: impl Into<String>) -> Self {
        Self { hint: hint.into(), ..self }
    }

    fn disabled(self, disabled: bool) -> Self {
        Self { disabled, ..self }
    }

    fn divider(self, divider: bool) -> Self {
        Self { divider, ..self }
    }

    fn asks(self, asks: impl Into<String>) -> Self {
        Self { asks: asks.into(), ..self }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub name: String,
    pub title: String,
    pub episode: String,
    pub look: Option<Look>,
    pub file: String,
    pub changing: String,
    pub error: String,
    pub disk_full: bool,
    pub retry: String,
    pub status: String,
    pub seen: String,
    pub details: String,
    pub badges: Vec<&'static str>,
    pub percent: Option<f64>,
    pub play: Option<Place>,
    pub buttons: Vec<Choice>,
    pub menu_title: String,
    pub menu_details: String,
    pub menu: Vec<Choice>,
}

fn title_choice(look: Option<&Look>) -> Option<Choice> {
    let look = look.filter(|look| look.spoiler)?;
    Some(if look.hidden {
        Choice::new(Act::ShowTitle, "Show title and picture")
    } else {
        Choice::new(Act::HideTitle, "Hide title and picture")
    })
}

fn line_choices(position: usize, length: usize, searching: bool) -> Vec<Choice> {
    let (first, last) = (position <= 1, position >= length);
    let mut choices = vec![Choice::new(Act::MoveToTop, "Move to top").disabled(first).divider(true)];
    if !searching {
        choices.push(Choice::new(Act::MoveUp, "Move up").disabled(first));
        choices.push(Choice::new(Act::MoveDown, "Move down").disabled(last));
    }
    choices.push(Choice::new(Act::MoveToBottom, "Move to bottom").disabled(last));
    choices
}

fn can_save(row: &Row) -> bool {
    row.finished() && row.anime_id != 0 && row.episodes.iter().any(|key| number(key) > 0)
}

pub fn to_save<'a>(rows: &'a [Row], scene: &Scene) -> Vec<&'a Row> {
    rows.iter().filter(|row| can_save(row) && scene.on_device(row) == OnDevice::No).collect()
}

fn device_choice(rows: &[Row], scene: &Scene) -> Option<Choice> {
    scene.saved?;
    let ready: Vec<&Row> = rows.iter().filter(|row| can_save(row)).collect();
    if ready.is_empty() {
        return None;
    }
    let left = to_save(rows, scene);
    if left.is_empty() {
        let saving = ready.iter().any(|row| scene.on_device(row) == OnDevice::Saving);
        let words = if saving { "Saving to this device" } else { "On this device" };
        return Some(Choice::new(Act::OpenSaved, words));
    }
    let count = episodes_in(left.iter().copied());
    let words = match (left.len() == ready.len(), count > 1) {
        (true, true) => format!(" all {count}"),
        (true, false) => String::new(),
        (false, true) => format!(" the other {}", episode_count(count)),
        (false, false) => " the other episode".into(),
    };
    Some(Choice::new(Act::SaveHere, format!("Save{words} to this device")))
}

fn progress_words(row: &Row, held: bool, next: bool, readied: &str) -> String {
    let percent = format!("{}%", whole_percent(row.percent));
    let said = |words: &str| format!("{words} · {percent}");
    if row.waits_for_engine() {
        return said("Waiting");
    }
    if row.checking {
        return said("Checking the file");
    }
    if !readied.is_empty() {
        return capital(readied);
    }
    if row.paused {
        return said(match (held, next) {
            (true, true) => "Next up",
            (true, false) => "Waiting its turn",
            (false, _) => "Paused",
        });
    }
    if !row.after.is_empty() {
        return said(&format!("Next in this pack, after episode {}", row.after));
    }
    if row.unanswered() {
        return said("Looking for people sharing this release");
    }
    joined(["Downloading".into(), percent, left_words(row)], " · ")
}

fn left_words(row: &Row) -> String {
    let missing = row.total_bytes as f64 - row.bytes_on_disk as f64;
    when(!row.paused && row.mbps != 0., || time_left(missing / (row.mbps * 1_000_000. / 8.)))
}

fn traffic(row: &Row, unit: SpeedUnit) -> [String; 3] {
    let peers = if row.peers == 1 { "peer" } else { "peers" };
    [
        format!("{} of {}", size(row.bytes_on_disk), size(row.total_bytes)),
        when(!row.paused && row.mbps != 0., || speed(row.mbps, unit)),
        when(!row.paused && row.peers != 0, || format!("{} {peers}", row.peers)),
    ]
}

fn keep_choice(row: &Row, scene: &Scene) -> Choice {
    let many = row.episodes.len() > 1;
    let them = if many { "them" } else { "it" };
    let until = if scene.kept_too { "watched".to_string() } else { format!("you remove {them}") };
    let all = format!("all {} episodes", row.episodes.len());
    if row.kept {
        let what = if many { &all } else { "it" };
        let hint = format!("Kept until {until}. Press to stop keeping {what}.");
        return Choice::new(Act::StopKeeping, "Stop keeping").hint(hint);
    }
    let what = when(many, || format!(" {all}"));
    Choice::new(Act::Keep, "Keep").hint(format!("Keep{what} until {until}."))
}

fn holds_place(queue: &[Queued], row: &Row) -> bool {
    let waits = |key: &String| {
        let pending = |wish: &&Queued| wish.state == QueueState::Pending;
        queue.iter().filter(pending).any(|wish| wish.anime_id == row.anime_id && wish.ep_key == *key)
    };
    !row.episodes.is_empty() && row.episodes.iter().all(waits)
}

fn pause_choice(row: &Row, held: bool) -> Choice {
    let waiting = row.paused && held;
    let hint = if row.waiting {
        "Works again once downloads carry on"
    } else if waiting {
        "Pause this one. It keeps its place in line."
    } else if !row.paused {
        "Pause this one. The next in line starts; \"Pause all\" stops everything."
    } else if row.wish_state() == Some(QueueState::Paused) {
        "Resume this one. It goes back in line, in its place."
    } else {
        "Resume this one"
    };
    let resumes = row.paused && !waiting && !row.waits_for_engine();
    let (act, label) = if resumes { (Act::Resume, "Resume") } else { (Act::Pause, "Pause") };
    Choice::new(act, label).hint(hint).disabled(row.waiting)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Nested {
    pub in_show: bool,
    pub all_kept: bool,
}

pub fn entry_card(entry: &Entry, nested: Nested, scene: &Scene) -> Card {
    match &entry.item {
        Item::Download(row, wish) => {
            let next = wish.as_ref().is_some_and(|wish| scene.is_next(wish));
            download_card(row, entry.position, next, nested, scene)
        }
        Item::Wish(wish, got) => wish_card(wish, got.as_ref(), entry.position, scene),
    }
}

pub fn download_card(row: &Row, position: Option<usize>, next: bool, nested: Nested, scene: &Scene) -> Card {
    let look = scene.row_look(row);
    let hidden = look.as_ref().is_some_and(|look| look.hidden);
    let facts = row.release_facts();
    let episode = capital(&row.episode_words());
    let unfinished = !row.finished();
    let held = holds_place(scene.queue, row);
    let on_device = scene.on_device(row);
    let first = row.first_episode();
    let retry = retry_note(row.wish.as_ref(), scene.stopped, scene.clock);
    let half = stopped(row) && !row.pinned && row.anime_id == 0 && row.episodes.is_empty();
    let interrupted = row.waits_for_engine() && row.wish_state() == Some(QueueState::Active);
    let in_line = position.filter(|_| row.wish.is_some() && row.anime_id != 0 && !interrupted);
    let readied = when(row.paused && row.readied_until != 0 && row.wish.is_none(), || {
        readied_note(row.readied_until, row.bytes_on_disk, scene.clock)
    });
    let named = facts.is_empty() && !row.title.is_empty() && !hidden && (!episode.is_empty() || !nested.in_show);
    let nameless = nested.in_show && episode.is_empty();
    let mut card = Card {
        name: row.spoken(),
        title: row.heading().to_string(),
        episode,
        file: when(named || nameless, || row.name.clone()),
        changing: scene.changing_to(row),
        percent: unfinished.then_some(row.percent),
        play: (row.anime_id != 0 && first > 0)
            .then(|| Place { anime_id: row.anime_id, ep_key: scene.starts_with(row) }),
        ..Card::default()
    };
    if !card.changing.is_empty() {
        card.changing.insert_str(0, "Changing to: ");
    }
    if !retry.is_empty() {
        card.retry = with_error(retry, row.wish.as_ref());
    }
    if unfinished && !row.warning.is_empty() {
        let short = row.free_bytes.filter(|free| *free < DISK_FULL_BELOW);
        let drive = if scene.host { crate::here::drive(&row.drive) } else { "the PC" };
        card.disk_full = short.is_some();
        card.error = short.map_or_else(
            || capital(&row.warning),
            |free| format!("Disk full · {drive} has {} free. It carries on once there's space.", size(free)),
        );
    }
    if unfinished {
        card.status = progress_words(row, held, next, &readied);
        let parts = traffic(row, scene.unit).into_iter().chain([row.together_words(), facts.clone()]);
        card.details = joined(parts, " · ");
    } else {
        let (count, watched) = (row.episodes.len(), scene.watched_in(row));
        card.seen = if row.one_video && (1..count).contains(&watched) {
            format!("{watched} of {count} watched")
        } else {
            look.as_ref().map(seen_words).unwrap_or_default()
        };
        card.details = joined([row.together_words(), facts.clone(), size(row.bytes_on_disk)], " · ");
    }
    card.badges.extend(row.pinned.then_some("Playing"));
    card.badges.extend((!unfinished && on_device == OnDevice::Saved).then_some("On this device"));
    if in_line.is_some() && unfinished {
        card.buttons.push(Choice::new(Act::DownloadNow, "Download now").hint(NOW_HINT));
    }
    if unfinished && !row.checking {
        card.buttons.push(pause_choice(row, held));
    }
    if half {
        card.buttons.push(Choice::new(Act::Remove, "Remove"));
    } else if !(nested.in_show && nested.all_kept) {
        card.buttons.push(keep_choice(row, scene));
    }
    let menu = &mut card.menu;
    menu.extend(card.play.is_some().then(|| Choice::new(Act::Play, "Play")));
    menu.extend((scene.host && row.bytes_on_disk > 0).then(|| Choice::new(Act::ShowInFolder, "Show in folder")));
    let changeable = !row.pinned && row.anime_id != 0 && row.episodes.len() == 1 && first > 0;
    menu.extend(changeable.then(|| Choice::new(Act::ChangeRelease, "Change release")));
    menu.extend(device_choice(std::slice::from_ref(row), scene));
    menu.extend(title_choice(look.as_ref()));
    menu.extend(
        in_line.into_iter().flat_map(|position| line_choices(position, line_length(scene.line), scene.searching)),
    );
    menu.push(
        Choice { hint: String::new(), ..keep_choice(row, scene) }.divider(row.wish.is_some() && position.is_some()),
    );
    let remove = if unfinished { "Stop and remove" } else { "Remove" };
    menu.extend((!row.pinned).then(|| Choice::new(Act::Remove, remove).divider(true)));
    card.menu_title = joined([card.episode.clone(), card.title.clone()], " · ");
    card.menu_details = if hidden { facts } else { row.name.clone() };
    card.look = look;
    card
}

fn with_error(note: String, wish: Option<&Queued>) -> String {
    let error = wish.and_then(|wish| wish.error.clone()).unwrap_or_default();
    joined([note, error], " · ")
}

fn seen_words(look: &Look) -> String {
    if look.watched {
        return "Watched".into();
    }
    when(look.percent > 0., || format!("{}% watched", rounded(look.percent).max(1)))
}

fn wish_card(wish: &Queued, got: Option<&Row>, position: Option<usize>, scene: &Scene) -> Card {
    let look = scene.look(wish.anime_id, &wish.ep_key);
    let hidden = look.as_ref().is_some_and(|look| look.hidden);
    let title = show_name(&wish.title, wish.anime_id);
    let failed = wish.state == QueueState::Failed;
    let paused = wish.state == QueueState::Paused;
    let in_line = position.filter(|_| paused || wish.state == QueueState::Pending);
    let retry = retry_note(Some(wish), scene.stopped, scene.clock);
    let status = if paused {
        "Paused"
    } else if !wish.found.is_empty() {
        "Found a release. Waiting for people sharing it."
    } else if wish.state == QueueState::Active && wish.release.is_empty() {
        "Finding a release…"
    } else if in_line.is_some() && scene.is_next(wish) {
        "Next up"
    } else {
        ""
    };
    let file = match got {
        Some(row) if hidden => row.release_facts(),
        Some(row) => row.name.clone(),
        None if !wish.release.is_empty() => format!("Chosen: {}", wish.release),
        None if hidden => String::new(),
        None => wish.found.clone(),
    };
    let percent = |row: &Row| format!("{}% · {}", whole_percent(row.percent), traffic(row, scene.unit)[0]);
    let change = "Change release: pick the one to download instead of what the search finds";
    let mut buttons = vec![Choice::new(Act::ChangeRelease, "Change release").hint(change)];
    if failed {
        buttons.push(Choice::new(Act::TryAgain, "Try again").hint("Try again"));
    } else if wish.state != QueueState::Active {
        buttons.push(Choice::new(Act::DownloadNow, "Download now").hint(NOW_HINT));
    }
    let leave = Choice::new(Act::LeaveQueue, "Remove from queue");
    buttons.push(match got {
        Some(row) => leave
            .hint("Remove from the queue and delete what it got")
            .asks(format!("Delete {}", size(row.bytes_on_disk))),
        None => leave.hint("Remove from the queue"),
    });
    let hold = if paused { Choice::new(Act::Resume, "Resume") } else { Choice::new(Act::Pause, "Pause") };
    let mut menu: Vec<Choice> = in_line.map(|_| hold).into_iter().chain(title_choice(look.as_ref())).collect();
    menu.extend(
        in_line.into_iter().flat_map(|position| line_choices(position, line_length(scene.line), scene.searching)),
    );
    Card {
        name: format!("{title} episode {}", wish.episode),
        episode: format!("Episode {}", wish.episode),
        error: wish.error.clone().filter(|_| failed).unwrap_or_default(),
        retry: when(!retry.is_empty(), || with_error(retry.clone(), Some(wish))),
        status: status.into(),
        file,
        details: got.map(percent).unwrap_or_default(),
        percent: got.map(|row| row.percent),
        buttons,
        menu_title: format!("Episode {} · {title}", wish.episode),
        menu,
        title,
        look,
        ..Card::default()
    }
}

pub fn hold_card(hold: &Hold, scene: &Scene) -> Card {
    let look = scene.look(hold.anime_id, &hold.episode.to_string());
    let title = show_name(&hold.title, hold.anime_id);
    let due = hold.until.saturating_mul(1000) > scene.clock.now;
    let when = if due { scene.clock.relative(hold.until) } else { "at the next check".into() };
    Card {
        name: format!("{title} episode {}", hold.episode),
        episode: format!("Episode {}", hold.episode),
        details: format!("Waiting for {} · takes the best there is {when}", hold.wants),
        buttons: vec![Choice::new(Act::TakeBest, "Download now").hint("Take the best release there is")],
        menu_title: format!("Episode {} · {title}", hold.episode),
        menu: title_choice(look.as_ref()).into_iter().collect(),
        title,
        look,
        ..Card::default()
    }
}

pub fn show_card(show: &Show, scene: &Scene) -> Card {
    let title = show_name(&show.title, show.anime_id);
    let episodes = episodes_in(&show.rows);
    let bytes = size(size_in(&show.rows));
    let watched = |row: &Row| {
        let seen = |key: &&String| scene.look(row.anime_id, key).is_some_and(|look| look.watched);
        row.episodes.iter().filter(seen).count()
    };
    let watched: usize = show.rows.iter().map(watched).sum();
    let all_kept = show.all_kept();
    let saved = show.rows.iter().all(|row| scene.on_device(row) == OnDevice::Saved);
    let removable: Vec<&Row> = show.rows.iter().filter(|row| !row.pinned).collect();
    let (act, label, hint) = if all_kept {
        (Act::StopKeeping, "Stop keeping all", "All kept. Press to stop keeping them".to_string())
    } else {
        let until = if scene.kept_too { "watched" } else { "you remove it" };
        (Act::Keep, "Keep all", format!("Keep every episode until {until}"))
    };
    let mut menu: Vec<Choice> = device_choice(&show.rows, scene).into_iter().collect();
    menu.push(Choice::new(act, label));
    if !removable.is_empty() {
        let words = format!("Remove {}", episode_count(episodes_in(removable.iter().copied())));
        let asks = format!("{words} · {}", size(size_in(removable.iter().copied())));
        menu.push(Choice::new(Act::Remove, words).divider(true).asks(asks));
    }
    let mut badges = Vec::new();
    badges.extend((removable.len() < show.rows.len()).then_some("Playing"));
    badges.extend(saved.then_some("On this device"));
    let details = joined(
        [format!("{episodes} episodes"), bytes.clone(), when(watched > 0, || format!("{watched} watched"))],
        " · ",
    );
    Card {
        name: title.clone(),
        details,
        badges,
        buttons: vec![Choice::new(act, label).hint(hint)],
        menu_title: title.clone(),
        menu_details: format!("{} · {bytes}", episode_count(episodes)),
        menu,
        title,
        ..Card::default()
    }
}

pub fn run_card(run: &Run) -> Card {
    let title = show_name(&run.title, run.anime_id);
    let count = episode_count(run.entries.len());
    let removable = run.removable();
    let again = Choice::new(Act::TryAgain, "Try again").hint("Try these episodes again");
    let mut menu = Vec::new();
    if !removable.is_empty() {
        let got = size_in(removable.iter().filter_map(|entry| entry.item.row()));
        let words = format!("Remove {}", episode_count(removable.len()));
        let asks = joined([words.clone(), when(got > 0, || size(got))], " · ");
        menu.push(Choice::new(Act::LeaveQueue, format!("{words} from queue")).asks(asks));
    }
    Card {
        name: title.clone(),
        details: count.clone(),
        error: run.headline().unwrap_or_default(),
        buttons: (!run.waiting).then_some(again).into_iter().collect(),
        menu_title: title.clone(),
        menu_details: count,
        menu,
        title,
        ..Card::default()
    }
}

pub fn offer_key(offer: &Better) -> String {
    format!("better:{}:{}", offer.anime_id, offer.info_hash)
}

pub fn visible_offers(offers: &[Better], hidden: &BTreeSet<String>) -> Vec<Better> {
    offers.iter().filter(|offer| !hidden.contains(&offer_key(offer))).cloned().collect()
}

pub fn dismissed_words(offer: &Better) -> (String, &'static str) {
    (format!("Won't offer that copy of {} again", offer.title), "Couldn't turn the offer down")
}

pub fn offer_card(offer: &Better, room: Option<&Cache>, host: bool) -> Card {
    let count = offer.episodes.len();
    let episodes = match offer.episodes.as_slice() {
        [only] => format!("episode {only}"),
        _ => format!("{count} episodes"),
    };
    let had = offer.kept_size > 0;
    let now = when(had, || format!(", now {}", size(offer.kept_size)));
    let whole = offer.size as f64;
    let more = if had { whole - offer.kept_size as f64 + whole / count as f64 } else { 0. };
    let mut note = "Each kept copy goes once its replacement is complete.".to_string();
    if let Some((room, free)) = room.and_then(|room| Some((room, room.free_bytes?))).filter(|(_, f)| more > *f as f64) {
        let place = match (host, room.drive.is_empty()) {
            (true, false) => crate::here::drive(&room.drive),
            (true, true) => "the drive",
            (false, _) => "the PC",
        };
        let needs = size_of(more);
        note.push_str(&format!(" This needs about {needs} more room, and {place} has {} free.", size(free)));
    }
    let replace = Choice { note, ..Choice::new(Act::Replace, "Replace").asks(format!("Replace {episodes}")) };
    Card {
        name: offer.title.clone(),
        title: offer.title.clone(),
        details: format!("{} · {episodes} · {}{now}", offer.release, size(offer.size)),
        file: format!("Kept now: {}", offer.kept),
        buttons: vec![replace, Choice::new(Act::DontOffer, "Don't offer again")],
        ..Card::default()
    }
}

pub fn empty_hint(kept_too: bool) -> &'static str {
    if kept_too {
        "Episodes you watch stay here for a while. Downloads are deleted once watched too."
    } else {
        "Episodes you watch stay here for a while. Episodes you download stay until you remove them."
    }
}

pub fn pickable(rows: &[Row]) -> Vec<&Row> {
    rows.iter().filter(|row| !row.pinned).collect()
}

pub struct Picked<'a> {
    pub rows: Vec<&'a Row>,
    pub not_shown: usize,
    pub whole_show: bool,
}

impl<'a> Picked<'a> {
    pub fn new(finished: &'a [Row], keys: &BTreeSet<String>, search: &str, blocks: &[Block]) -> Self {
        let rows: Vec<&Row> = pickable(finished).into_iter().filter(|row| keys.contains(&row.key)).collect();
        let mut shown: BTreeSet<&str> = BTreeSet::new();
        for block in blocks {
            match block {
                Block::Entry(Entry { item: Item::Download(row, _), .. }) => {
                    shown.insert(&row.key);
                }
                Block::Show(show) => shown.extend(show.rows.iter().map(|row| row.key.as_str())),
                _ => {}
            }
        }
        let missing = rows.iter().copied().filter(|row| !shown.contains(row.key.as_str()));
        let not_shown = if search.trim().is_empty() { 0 } else { episodes_in(missing) };
        let mut shows: BTreeMap<i64, Vec<&Row>> = BTreeMap::new();
        for row in finished.iter().filter(|row| row.anime_id != 0) {
            shows.entry(row.anime_id).or_default().push(row);
        }
        let whole = |rows: &Vec<&Row>| {
            rows.len() > 1
                && rows.iter().any(|row| keys.contains(&row.key))
                && rows.iter().all(|row| row.pinned || keys.contains(&row.key))
        };
        Self { not_shown, whole_show: shows.values().any(whole), rows }
    }

    pub fn must_ask(&self) -> bool {
        episodes_in(self.rows.iter().copied()) > ASK_OVER || self.whole_show || self.not_shown > 0
    }

    pub fn bar(&self, asking: bool) -> (String, String) {
        let rows = || self.rows.iter().copied();
        pick_bar(episodes_in(rows()), self.not_shown, size_in(rows()), crate::here::the_pc(), asking)
    }
}

pub fn pick_bar(count: usize, not_shown: usize, bytes: i64, from: &str, asking: bool) -> (String, String) {
    let words = episode_count(count);
    let missing = |text: String| when(not_shown > 0, || text);
    if asking && count > 0 {
        let missing = missing(format!(", {} of them not shown", grouped(not_shown)));
        return (format!("Remove {words} from {from}{missing}?"), format!("Remove {words}"));
    }
    let missing = missing(format!(" · {} not shown", grouped(not_shown)));
    if count == 0 {
        return (format!("Tick the episodes to remove{missing}"), "Remove".into());
    }
    (format!("{words} selected{missing}"), format!("Remove {words} · {}", size(bytes)))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Removing {
    pub rows: Vec<Row>,
    pub keys: Vec<String>,
    pub message: String,
}

pub fn removing(rows: &[Row]) -> Result<Removing, String> {
    let left: Vec<Row> = rows.iter().filter(|row| !row.pinned).cloned().collect();
    let message = match (left.as_slice(), rows) {
        ([], [only]) => return Err(format!("Can't remove {} while it plays", only.label())),
        ([], []) => return Err(String::new()),
        ([], _) => return Err("Can't remove these while they play".into()),
        ([only], _) => format!("Removed {}", only.label()),
        (many, _) => format!("Removed {}", episode_count(episodes_in(many))),
    };
    Ok(Removing { keys: left.iter().map(Row::hide_key).collect(), rows: left, message })
}

pub fn not_removed_words(left: &[Row], why: &str) -> String {
    let count = episodes_in(left);
    let why = if why.is_empty() { "something went wrong" } else { why };
    if count > 1 {
        return format!("Couldn't delete: {} are still there. {}", episode_count(count), capital(why));
    }
    format!("Couldn't delete: {why}")
}

pub fn kept_words(rows: &[Row], kept_too: bool) -> String {
    let (what, one) = match rows {
        [only] => (only.label(), true),
        many => (episode_count(episodes_in(many)), false),
    };
    let pick = |alone: &'static str, many: &'static str| if one { alone } else { many };
    if rows.iter().any(|row| row.kept) {
        return format!("Stopped keeping {what}. {} can be deleted again to free space.", pick("It", "They"));
    }
    let then = if kept_too {
        pick("It is still deleted once watched.", "They are still deleted once watched.")
    } else {
        pick("It stays until you remove it.", "They stay until you remove them.")
    };
    format!("Kept {what}. {then}")
}

pub fn set_kept(items: &mut [Download], hash: &str, kept: bool, file: Option<i64>) {
    for item in items.iter_mut().filter(|item| item.info_hash == hash) {
        for part in item.parts.iter_mut().filter(|part| file.is_none_or(|file| part.file_index == file)) {
            part.kept = kept;
        }
        item.kept = if file.is_some() { item.parts.iter().any(|part| part.kept) } else { kept };
    }
}

pub fn left_queue_words(wish: &Queued) -> String {
    let title = if wish.title.is_empty() { "it" } else { &wish.title };
    format!("Removed {title} episode {} from the queue", wish.episode)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PutBack {
    Take { info_hash: String, release: String, in_line: bool },
    Download,
    Before(Place),
    Pause,
}

pub fn put_back(wish: &Queued, line: &[Item]) -> Vec<PutBack> {
    let mut steps = vec![if wish.info_hash.is_empty() {
        PutBack::Download
    } else {
        PutBack::Take {
            info_hash: wish.info_hash.clone(),
            release: wish.release.clone(),
            in_line: wish.state != QueueState::Active,
        }
    }];
    let wishes: Vec<&Queued> = line.iter().filter_map(Item::wish).collect();
    let after = wishes.iter().skip_while(|other| spot(other) != spot(wish)).skip(1);
    let waits = |other: &&&Queued| matches!(other.state, QueueState::Pending | QueueState::Paused);
    if let Some(next) = after.copied().find(|other| waits(&other)) {
        steps.push(PutBack::Before(Place { anime_id: next.anime_id, ep_key: next.ep_key.clone() }));
    }
    if wish.state == QueueState::Paused {
        steps.push(PutBack::Pause);
    }
    steps
}

pub fn retry_all(failed: &[Item]) -> Vec<(i64, Vec<i64>)> {
    let mut shows: Vec<(i64, Vec<i64>)> = Vec::new();
    for wish in failed.iter().filter_map(Item::wish) {
        match shows.iter_mut().find(|(id, _)| *id == wish.anime_id) {
            Some((_, episodes)) => episodes.push(wish.episode),
            None => shows.push((wish.anime_id, vec![wish.episode])),
        }
    }
    shows
}

#[derive(Clone, Debug, PartialEq)]
pub struct Leaving<T> {
    pub id: u64,
    pub keys: Vec<String>,
    pub what: T,
    due: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Undo<T> {
    hidden: BTreeSet<String>,
    leaving: Vec<Leaving<T>>,
    next: u64,
}

impl<T> Default for Undo<T> {
    fn default() -> Self {
        Self { hidden: BTreeSet::new(), leaving: Vec::new(), next: 1 }
    }
}

impl<T> Undo<T> {
    pub fn hidden(&self) -> &BTreeSet<String> {
        &self.hidden
    }

    pub fn remove(&mut self, keys: Vec<String>, what: T, now: i64) -> u64 {
        let id = self.next;
        self.next += 1;
        self.hidden.extend(keys.iter().cloned());
        self.leaving.push(Leaving { id, keys, what, due: Some(now + UNDO_FOR) });
        id
    }

    pub fn hold(&mut self, id: u64) {
        self.set_due(id, None);
    }

    pub fn restart(&mut self, id: u64, now: i64) {
        self.set_due(id, Some(now + UNDO_FOR));
    }

    fn set_due(&mut self, id: u64, due: Option<i64>) {
        for one in self.leaving.iter_mut().filter(|one| one.id == id) {
            one.due = due;
        }
    }

    pub fn next_due(&self) -> Option<i64> {
        self.leaving.iter().filter_map(|one| one.due).min()
    }

    fn take(&mut self, wanted: impl Fn(&Leaving<T>) -> bool) -> Vec<Leaving<T>> {
        let (taken, left) = std::mem::take(&mut self.leaving).into_iter().partition(wanted);
        self.leaving = left;
        taken
    }

    pub fn due(&mut self, now: i64) -> Vec<Leaving<T>> {
        self.take(|one| one.due.is_some_and(|due| due <= now))
    }

    pub fn finish(&mut self, id: u64) -> Option<Leaving<T>> {
        self.take(|one| one.id == id).pop()
    }

    pub fn finish_all(&mut self) -> Vec<Leaving<T>> {
        self.take(|_| true)
    }

    pub fn undo(&mut self, id: u64) -> Option<Leaving<T>> {
        let one = self.finish(id)?;
        self.settled(&one.keys);
        Some(one)
    }

    pub fn cancel(&mut self, key: &str) -> Vec<u64> {
        let taken = self.take(|one| one.keys.iter().any(|own| own == key));
        taken.iter().for_each(|one| self.settled(&one.keys));
        taken.iter().map(|one| one.id).collect()
    }

    pub fn settled(&mut self, keys: &[String]) {
        keys.iter().for_each(|key| {
            self.hidden.remove(key);
        });
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum PanelLine {
    Row(Box<Row>),
    Wish { wish: Queued, got: Option<Box<Row>>, note: String },
    Waiting(String),
    Failed { anime_id: i64, episodes: Vec<i64>, why: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct PanelShow {
    pub anime_id: i64,
    pub key: String,
    pub title: String,
    pub cover: Option<String>,
    pub lines: Vec<PanelLine>,
}

pub fn episode_span(numbers: &[i64]) -> String {
    let sorted: Vec<i64> = numbers.iter().copied().collect::<BTreeSet<_>>().into_iter().collect();
    if let [only] = sorted.as_slice() {
        return format!("Episode {only}");
    }
    let runs: Vec<String> = sorted
        .chunk_by(|one, next| *next == one + 1)
        .map(|run| match run {
            [first, .., last] => format!("{first}–{last}"),
            [only] => only.to_string(),
            [] => String::new(),
        })
        .collect();
    if runs.len() > 4 { format!("{} episodes", sorted.len()) } else { format!("Episodes {}", runs.join(", ")) }
}

pub fn panel(sections: &Sections) -> Vec<PanelShow> {
    let wish_line = |wish: &Queued, got: Option<&Row>, note: &str| PanelLine::Wish {
        wish: wish.clone(),
        got: got.cloned().map(Box::new),
        note: note.to_string(),
    };
    let mut lines: Vec<PanelLine> = Vec::new();
    for wish in &sections.searching {
        let note = if wish.found.is_empty() { "Finding a release…" } else { "Waiting for people sharing it" };
        lines.push(wish_line(wish, None, note));
    }
    lines.extend(sections.active.iter().chain(&sections.held).map(|row| PanelLine::Row(Box::new(row.clone()))));
    for wish in &sections.waiting {
        lines.push(wish_line(wish, None, if wish.state == QueueState::Paused { "paused" } else { "waiting" }));
    }
    for item in &sections.failed {
        if let Item::Wish(wish, got) = item {
            lines.push(wish_line(wish, got.as_ref(), wish.error.as_deref().unwrap_or("failed")));
        }
    }
    let mut shows: Vec<PanelShow> = Vec::new();
    for line in lines {
        let (anime_id, key, title, cover) = match &line {
            PanelLine::Row(row) if row.anime_id == 0 || row.title.is_empty() => {
                (row.anime_id, format!("t-{}", row.info_hash), row.heading().to_string(), row.cover.clone())
            }
            PanelLine::Row(row) => (row.anime_id, format!("a-{}", row.anime_id), row.title.clone(), row.cover.clone()),
            PanelLine::Wish { wish, .. } => {
                let title = show_name(&wish.title, wish.anime_id);
                (wish.anime_id, format!("a-{}", wish.anime_id), title, wish.cover.clone())
            }
            PanelLine::Waiting(_) | PanelLine::Failed { .. } => continue,
        };
        match shows.iter_mut().find(|show| show.key == key) {
            Some(show) => show.lines.push(line),
            None => shows.push(PanelShow { anime_id, key, title, cover, lines: vec![line] }),
        }
    }
    shows.iter_mut().for_each(gather_waiting);
    shows.iter_mut().for_each(gather_failed);
    shows
}

fn bare_reason(wish: &Queued) -> String {
    wish.error.as_deref().unwrap_or_default().replacen(&format!(" for episode {}", wish.episode), "", 1)
}

fn gather_failed(show: &mut PanelShow) {
    let mut lines: Vec<PanelLine> = Vec::new();
    for line in std::mem::take(&mut show.lines) {
        let PanelLine::Wish { wish, got: None, .. } = &line else {
            lines.push(line);
            continue;
        };
        if wish.state != QueueState::Failed {
            lines.push(line);
            continue;
        }
        let reason = bare_reason(wish);
        let known = lines.iter_mut().find_map(|line| match line {
            PanelLine::Failed { episodes, why, .. } if *why == reason => Some(episodes),
            _ => None,
        });
        if let Some(episodes) = known {
            episodes.push(wish.episode);
            continue;
        }
        let twin = lines.iter().position(|line| {
            matches!(line, PanelLine::Wish { wish: own, got: None, .. }
                if own.state == QueueState::Failed && bare_reason(own) == reason)
        });
        match (
            twin,
            twin.and_then(|at| if let PanelLine::Wish { wish, .. } = &lines[at] { Some(wish.episode) } else { None }),
        ) {
            (Some(at), Some(first)) => {
                let episodes = vec![first, wish.episode];
                lines[at] = PanelLine::Failed { anime_id: wish.anime_id, episodes, why: reason };
            }
            _ => lines.push(line),
        }
    }
    show.lines = lines;
}

fn gather_waiting(show: &mut PanelShow) {
    let waits = |line: &PanelLine| match line {
        PanelLine::Wish { wish, got: None, note }
            if note == "waiting" && wish.error.as_deref().unwrap_or("").is_empty() =>
        {
            Some(wish.episode)
        }
        _ => None,
    };
    let numbers: Vec<i64> = show.lines.iter().filter_map(waits).collect();
    let Some(first) = show.lines.iter().position(|line| waits(line).is_some()) else { return };
    show.lines[first] = PanelLine::Waiting(episode_span(&numbers));
    show.lines.retain(|line| waits(line).is_none());
}

pub fn row_progress(row: &Row, unit: SpeedUnit, clock: Clock) -> String {
    progress_parts(row, format!("{}%", whole_percent(row.percent)), unit, clock)
}

pub fn row_details(row: &Row, unit: SpeedUnit, clock: Clock) -> String {
    capital(&progress_parts(row, left_words(row), unit, clock))
}

pub fn row_hold(row: &Row, queue: &[Queued]) -> Option<Choice> {
    (!row.finished() && !row.checking).then(|| pause_choice(row, holds_place(queue, row)))
}

pub fn panel_counts(sections: &Sections, unit: SpeedUnit) -> String {
    let some = |count: usize, what: &str| when(count > 0, || format!("{count} {what}"));
    let in_line = |row: &&Row| row.waits_for_engine() || row.wish_state() == Some(QueueState::Pending);
    let rows = sections.held.iter().filter(in_line).count();
    let wishes = sections.waiting.iter().filter(|wish| wish.state != QueueState::Paused).count();
    let paused = sections.held.len() - rows + sections.waiting.len() - wishes;
    let mbps = total_speed(&sections.active);
    joined(
        [
            some(sections.active.len() + sections.searching.len(), "downloading"),
            some(rows + wishes, "waiting"),
            some(paused, "paused"),
            some(sections.failed.len(), "failed"),
            when(mbps > 0., || speed(mbps, unit)),
        ],
        " · ",
    )
}

fn progress_parts(row: &Row, lead: String, unit: SpeedUnit, clock: Clock) -> String {
    let waits = row.waits_for_engine();
    let readied = row.readied_until != 0 && row.wish.is_none() && !waits;
    let in_line = waits || row.wish_state() == Some(QueueState::Pending);
    let [bytes, rate, peers] = traffic(row, unit);
    let parts = [
        when(!row.after.is_empty(), || format!("next in this pack, after episode {}", row.after)),
        lead,
        bytes,
        rate,
        peers,
        when(row.unanswered(), || "no one is sending right now".into()),
        when(row.paused && !readied, || if in_line { "waiting".into() } else { "paused".into() }),
        when(readied, || readied_note(row.readied_until, row.bytes_on_disk, clock)),
        when(row.checking, || "checking file".into()),
    ];
    joined(parts, " · ")
}

pub fn report(sections: &Sections, unit: SpeedUnit, stopped: bool, clock: Clock) -> String {
    let waits = |wish: Option<&Queued>| {
        let note = retry_note(wish, stopped, clock);
        let error = wish.and_then(|wish| wish.error.as_deref()).unwrap_or_default();
        when(!note.is_empty(), || format!(" · {note}: {error}"))
    };
    let wished = |wish: &Queued, got: Option<&Row>| {
        let title = show_name(&wish.title, wish.anime_id);
        let on_disk = got.map(|row| format!(" · {}% on disk", whole_percent(row.percent))).unwrap_or_default();
        let paused = if wish.state == QueueState::Paused { " · paused" } else { "" };
        let mut end = waits(Some(wish));
        if let Some(error) = wish.error.as_ref().filter(|error| end.is_empty() && !error.is_empty()) {
            end = format!(" · {error}");
        }
        format!("- {title} episode {}{on_disk}{paused}{end}", wish.episode)
    };
    let searching = |wish: &Queued| {
        let how = if wish.found.is_empty() {
            "finding a release".into()
        } else {
            format!("waiting for people sharing {}", wish.found)
        };
        format!("{} · {how}", wished(wish, None))
    };
    let loading = |row: &Row| {
        let playing = if row.pinned { " · playing" } else { "" };
        let kept = if row.kept { " · kept" } else { "" };
        let name = when(!row.title.is_empty(), || format!("\n  {}", row.name));
        let progress = row_progress(row, unit, clock);
        format!("- {} · {progress}{playing}{kept}{}{name}", row.label(), waits(row.wish.as_ref()))
    };
    let kept = |row: &Row| {
        let kept = if row.kept { " · kept" } else { "" };
        format!("- {} · {}{kept}", row.label(), size(row.bytes_on_disk))
    };
    let on_disk = sections.failed.iter().filter_map(|item| Some(wished(item.wish()?, item.row())));
    let groups: [(&str, Vec<String>); 6] = [
        ("Downloading", sections.searching.iter().map(searching).chain(sections.active.iter().map(loading)).collect()),
        (
            "Waiting",
            sections.held.iter().map(loading).chain(sections.waiting.iter().map(|wish| wished(wish, None))).collect(),
        ),
        ("Loaded ahead", sections.ahead.iter().map(loading).collect()),
        ("Failed", on_disk.collect()),
        ("Half downloads", sections.half.iter().map(loading).collect()),
        ("On disk", sections.finished.iter().map(kept).collect()),
    ];
    let mut text = format!("Yoru downloads at {}", clock.exact_time(clock.now));
    for (name, lines) in groups.iter().filter(|(_, lines)| !lines.is_empty()) {
        text.push_str(&format!("\n\n{name} ({})\n{}", lines.len(), lines.join("\n")));
    }
    text.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::downloads::Part;

    const CLOCK: Clock = Clock { now: 1_000_000, twelve_hours: false, offset: &|_| 0 };

    fn file(hash: &str, episode: &str, percent: f64) -> Download {
        Download {
            info_hash: hash.into(),
            name: format!("[G] Show - {episode}.mkv"),
            title: "Show".into(),
            anime_id: 7,
            episode: episode.into(),
            episodes: vec![episode.into()],
            total_bytes: 1000,
            bytes_on_disk: (percent * 10.) as i64,
            percent,
            files: 1,
            ..Download::default()
        }
    }

    fn wish(episode: i64, state: QueueState) -> Queued {
        Queued { anime_id: 7, ep_key: episode.to_string(), episode, title: "Show".into(), state, ..Queued::default() }
    }

    #[test]
    fn many_failures_are_told_once() {
        let failed = |episode: i64, why: &str| Queued {
            error: Some(why.replace('N', &episode.to_string())),
            ..wish(episode, QueueState::Failed)
        };
        let same = "no release found for episode N";
        let queue = [failed(1, same), failed(2, same), failed(3, same), failed(9, "the drive is full")];
        let sections = sorted(&[], &queue);
        let shows = panel(&sections);
        assert_eq!(shows[0].lines.len(), 2);
        let PanelLine::Failed { episodes, why, .. } = &shows[0].lines[0] else { panic!("{:?}", shows[0].lines) };
        assert_eq!((episodes.as_slice(), why.as_str()), ([1, 2, 3].as_slice(), "no release found"));
        let entries = sections.failed.iter().cloned().map(|item| Entry { item, position: None }).collect();
        let run = in_runs(entries, false).into_iter().find_map(|block| match block {
            Block::Run(run) => Some(run),
            _ => None,
        });
        let run = run.unwrap();
        assert_eq!((run.reason(), run.headline().as_deref()), (None, Some("no release found · 1 other reason")));
        assert!(Folds::default().folded(&run));
    }

    fn sorted(items: &[Download], queue: &[Queued]) -> Sections {
        let rows = episode_rows(items, &mut Growth::default(), 0);
        Sections::sort(rows, queue, &BTreeSet::new())
    }

    fn view<'a>(sections: &'a Sections, items: &'a [Download]) -> View<'a> {
        View {
            items,
            sections,
            holds: &[],
            offers: &[],
            order: None,
            search: "",
            sort: Sort::Recent,
            at_once: 2,
            tidy: Tidy::new("off", "false"),
        }
    }

    #[test]
    fn rows_fall_into_their_groups() {
        let paused = Download { paused: true, ..file("b", "2", 20.) };
        let items = [file("a", "1", 40.), paused, file("c", "3", 100.)];
        let queue = [wish(2, QueueState::Paused), wish(4, QueueState::Pending), wish(5, QueueState::Failed)];
        let sections = sorted(&items, &queue);
        let keys = |rows: &[Row]| rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&sections.active), ["a"]);
        assert_eq!(keys(&sections.held), ["b"]);
        assert_eq!(keys(&sections.finished), ["c"]);
        assert_eq!(sections.waiting.iter().map(|wish| wish.episode).collect::<Vec<_>>(), [4]);
        assert_eq!(sections.failed.len(), 1);
    }

    #[test]
    fn the_small_window_counts_what_moves_and_what_waits() {
        let items = [
            Download { mbps: 8., ..file("a", "1", 30.) },
            Download { mbps: 4., ..file("b", "2", 60.) },
            Download { paused: true, ..file("c", "3", 10.) },
        ];
        let queue = [
            wish(4, QueueState::Pending),
            wish(5, QueueState::Pending),
            wish(6, QueueState::Paused),
            wish(7, QueueState::Failed),
        ];
        let sections = sorted(&items, &queue);
        let words = panel_counts(&sections, SpeedUnit::Bits);
        assert_eq!(words, "2 downloading · 2 waiting · 2 paused · 1 failed · 12.0 Mbps");
        assert_eq!(panel_counts(&Sections::default(), SpeedUnit::Bits), "");
        let held = &sections.held[0];
        assert_eq!(row_hold(held, &queue).map(|hold| hold.act), Some(Act::Resume));
        assert_eq!(row_hold(&sections.active[0], &queue).map(|hold| hold.act), Some(Act::Pause));
    }

    #[test]
    fn a_drop_moves_the_line() {
        let queue = [1, 2, 3].map(|episode| Queued { anime_id: episode, ..wish(episode, QueueState::Pending) });
        let sections = sorted(&[], &queue);
        let view = view(&sections, &[]);
        let (line, blocks) = (view.line(), view.blocks());
        let lane = Lane::new(&line, &blocks, &Folds::default());
        assert_eq!(lane.spots, ["q-1-1", "q-2-2", "q-3-3"]);
        let drop = lane.drop("q-3-3", "q-1-1").expect("a move");
        assert_eq!(drop.order, ["q-3-3", "q-1-1", "q-2-2"]);
        assert_eq!((drop.shift, drop.target.anime_id), (Shift::Before, 1));
        assert!(lane.drop("q-1-1", "q-1-1").is_none());
        assert!(lane.drop("q-1-1", "gone").is_none());
    }

    #[test]
    fn put_back_returns_a_wish_to_its_place() {
        let queue = [wish(1, QueueState::Paused), wish(2, QueueState::Pending)];
        let line = sorted(&[], &queue).line;
        let before = PutBack::Before(Place { anime_id: 7, ep_key: "2".into() });
        assert_eq!(put_back(&queue[0], &line), [PutBack::Download, before, PutBack::Pause]);
        assert_eq!(put_back(&queue[1], &line), [PutBack::Download]);
    }

    #[test]
    fn the_top_is_offered_while_searching_too() {
        let acts = |searching| line_choices(2, 5, searching).iter().map(|choice| choice.act).collect::<Vec<_>>();
        assert_eq!(acts(true), [Act::MoveToTop, Act::MoveToBottom]);
        assert_eq!(acts(false), [Act::MoveToTop, Act::MoveUp, Act::MoveDown, Act::MoveToBottom]);
        assert!(line_choices(1, 5, true)[0].disabled && !line_choices(2, 5, true)[0].disabled);
    }

    #[test]
    fn put_back_passes_over_what_has_no_place_in_line() {
        let states = [QueueState::Pending, QueueState::Active, QueueState::Failed, QueueState::Paused];
        let line: Vec<Item> = (1..).zip(states).map(|(at, state)| Item::Wish(wish(at, state), None)).collect();
        let before = PutBack::Before(Place { anime_id: 7, ep_key: "4".into() });
        assert_eq!(put_back(&wish(1, QueueState::Pending), &line), [PutBack::Download, before]);
    }

    #[test]
    fn undo_waits_ten_seconds() {
        let mut undo = Undo::default();
        let first = undo.remove(vec!["pc:a".into()], "a", 0);
        let second = undo.remove(vec!["pc:b".into()], "b", 1000);
        assert_eq!(undo.next_due(), Some(10_000));
        assert!(undo.due(9_999).is_empty());
        assert_eq!(undo.undo(second).map(|one| one.what), Some("b"));
        assert!(undo.undo(second).is_none());
        undo.hold(first);
        assert!(undo.due(60_000).is_empty());
        undo.restart(first, 60_000);
        let gone = undo.due(70_000);
        assert_eq!(gone.len(), 1);
        assert!(undo.hidden().contains("pc:a"));
        undo.settled(&gone[0].keys);
        assert!(undo.hidden().is_empty());
    }

    #[test]
    fn a_line_on_mobile_data_says_what_it_waits_for() {
        let queue = Queue { mobile: true, ..Queue::default() };
        let waits = sorted(&[], &[wish(1, QueueState::Pending)]);
        let told = |queue: &Queue, host| notices(None, queue, &waits, host);
        assert!(all_stopped(&queue));
        assert!(notices(None, &queue, &sorted(&[], &[]), true).is_empty());
        assert_eq!(told(&queue, true).iter().map(|told| told.kind).collect::<Vec<_>>(), [NoticeKind::Mobile]);
        assert_eq!(told(&queue, true)[0].buttons, [USE_MOBILE]);
        assert!(told(&queue, false)[0].buttons.is_empty());
        let paused = Queue { paused: true, ..queue };
        assert_eq!(told(&paused, true).iter().map(|told| told.kind).collect::<Vec<_>>(), [NoticeKind::Paused]);
    }

    #[test]
    fn words_of_a_try_and_of_a_span() {
        let later = Queued { retry_at: CLOCK.now + 60_000, ..wish(1, QueueState::Pending) };
        assert_eq!(retry_note(Some(&later), false, CLOCK), "tries again at 00:17");
        assert_eq!(retry_note(None, false, CLOCK), "");
        assert_eq!(episode_span(&[3, 1, 2, 5, 5]), "Episodes 1–3, 5");
        assert_eq!(episode_span(&[4]), "Episode 4");
        assert_eq!(kept_words(&sorted(&[file("c", "3", 100.)], &[]).finished, false).split('.').count(), 3);
    }

    #[test]
    fn names_sort_as_people_read_them() {
        let mut names = ["pokémon", "zero", "86", "(x)", "pokemon", "k-on!", "k", "ōkami"];
        names.sort_by(|one, other| by_name(one, other));
        assert_eq!(names, ["(x)", "86", "k", "k-on!", "ōkami", "pokemon", "pokémon", "zero"]);
        let mut titles = ["Zero", "K-On!", "Ōkami", "your lie in april", "Cafe", "cafe"];
        titles.sort_by(|one, other| by_name(one, other));
        assert_eq!(titles, ["cafe", "Cafe", "K-On!", "Ōkami", "your lie in april", "Zero"]);
    }

    #[test]
    fn a_pack_row_has_only_its_own_episode() {
        let part = |file_index: i64| Part { file_index, ep_key: file_index.to_string(), ..Part::default() };
        let parts = vec![part(1), part(2)];
        let pack = Download { episodes: vec!["1".into(), "2".into()], parts, files: 2, ..file("p", "1", 0.) };
        let rows = episode_rows(&[pack, file("a", "3", 0.)], &mut Growth::default(), 0);
        assert_eq!(rows.iter().map(|row| row.episodes.join(",")).collect::<Vec<_>>(), ["1", "2", "3"]);
    }

    #[test]
    fn episodes_in_one_video_share_a_row() {
        let part = Part { ep_key: "212".into(), also: vec!["213".into()], ..Part::default() };
        let episodes = vec!["212".into(), "213".into()];
        let video = Download { parts: vec![part], episodes, ..file("v", "212, 213", 100.) };
        let row = episode_rows(&[video], &mut Growth::default(), 0).remove(0);
        assert!(row.one_video);
        assert_eq!(
            (row.episode_words(), row.together_words()),
            ("episodes 212–213".into(), "Both in one video".into())
        );
        assert_eq!(span(&["3".into(), "5".into()]), "3, 5");
    }

    #[test]
    fn parts_of_one_story_have_one_title() {
        let shared = |titles: &[&str]| shared_title(&titles.iter().map(|title| title.to_string()).collect::<Vec<_>>());
        assert_eq!(shared(&["The Lost Boat (Part 1)", "The Lost Boat (Part 2)"]), "The Lost Boat");
        assert_eq!(shared(&["Mystery, Part One", "Mystery, Part Two"]), "Mystery");
        assert_eq!(shared(&["The Party", "A Part of Me"]), "The Party + A Part of Me");
        assert_eq!(shared(&["Part 1", "Part 2"]), "Part 1 + Part 2");
        assert_eq!(shared(&["", "Later"]), "Later");
    }

    #[test]
    fn keeping_one_file_of_a_pack() {
        let part = |file_index| Part { file_index, ..Part::default() };
        let mut items = [Download { info_hash: "p".into(), parts: vec![part(1), part(2)], ..Download::default() }];
        set_kept(&mut items, "p", true, Some(2));
        assert_eq!(items[0].parts.iter().map(|part| part.kept).collect::<Vec<_>>(), [false, true]);
        assert!(items[0].kept);
        set_kept(&mut items, "p", false, Some(2));
        assert!(!items[0].kept);
    }
}
