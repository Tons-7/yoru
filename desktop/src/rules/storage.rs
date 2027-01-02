use std::collections::BTreeSet;

use crate::here::{self, the_pc};
use crate::server::downloads::{Cache, Cleared, Download, Full, Remove, Short};
use crate::server::episodes::{Release, Releases, Search};
use crate::server::library::{Folder, Local, LocalFile, LocalKind, Scan, Shelved};
use crate::server::settings::Range;

use super::activity::{capital, episode_count, joined, place_word, rounded, size, time_left, trimmed, when};
use super::downloads::{Row, Sections, episodes_in, size_in, visible_items};

const GIGABYTE: i64 = 1 << 30;
const LOW_SHARE: f64 = 0.1;
const LOW_BYTES: i64 = 10 * GIGABYTE;
const ENOUGH_BYTES: i64 = 3 * LOW_BYTES;
const BUDGETS: [i64; 5] = [5, 10, 20, 40, 80];
const DAY: i64 = 86_400_000;
const NAMED: usize = 3;
const LONG_NOTES: usize = 140;
const READY_SHOWS: usize = 5;
const UNREAD: &str = ": not readable; its files were left as they were";
const TOO_LARGE: &str = "larger than the automatic size limit";
pub const WAITS_FOR_WIFI: &str = "Waits for Wi-Fi";
pub const OUT_OF_REACH: &str = "Can't reach Yoru";

pub const LOOK_AGAIN_AFTER_CLEANING: i64 = 12_000;
pub const LOOK_AGAIN_AFTER_WATCHED: i64 = 1500;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Storage {
    pub line: String,
    pub low: bool,
    pub bar: Option<(f64, f64)>,
    pub can_free: bool,
}

pub struct Space<'a> {
    pub cache: Option<&'a Cache>,
    pub items: Option<&'a [Download]>,
    pub hidden: &'a BTreeSet<String>,
    pub sections: &'a Sections,
    pub short: Option<&'a Short>,
    pub host: bool,
}

impl Space<'_> {
    pub fn card(&self) -> Option<Storage> {
        let sum = |items: &mut dyn Iterator<Item = &Download>| {
            items.map(|item| item.bytes_on_disk).fold(0, i64::saturating_add)
        };
        let used = self.items.map_or(0, |items| sum(&mut visible_items(items, self.hidden).into_iter()));
        let on_disk = self.items.map(|items| sum(&mut items.iter()));
        let away = self.cache.is_some_and(|cache| cache.away);
        let free = self.cache.filter(|_| !away).and_then(|cache| cache.free_bytes);
        let total = self.cache.and_then(|cache| cache.total_bytes).filter(|total| *total != 0);
        if on_disk.is_none() && free.is_none() && !away {
            return None;
        }
        let short_of = |free: i64| match total {
            Some(total) => free < ENOUGH_BYTES && (free as f64 / total as f64) < LOW_SHARE,
            None => free < LOW_BYTES,
        };
        let low = self.short.is_some() || free.is_some_and(short_of);
        let rest = |((total, free), here): ((i64, i64), i64)| total.saturating_sub(here).saturating_sub(free).max(0);
        let other = total.zip(free).zip(on_disk).map_or(0, rest);
        let whole = total.unwrap_or(used.saturating_add(other).saturating_add(free.unwrap_or(0)));
        let share = |bytes: i64| (bytes as f64 / whole as f64 * 100.).min(100.);
        Some(Storage {
            line: if away { self.away_words().into() } else { self.line(used, on_disk.is_some(), free, low) },
            low: low || away,
            bar: free.filter(|_| whole > 0).map(|_| (share(used), share(other))),
            can_free: free_rows(self.sections).iter().any(FreeRow::enabled),
        })
    }

    fn away_words(&self) -> &'static str {
        if self.host {
            "The episodes drive isn't connected. Connect it to play and download again."
        } else {
            "The episodes drive isn't connected to the PC."
        }
    }

    fn line(&self, used: i64, known: bool, free: Option<i64>, low: bool) -> String {
        let drive = self.cache.map(|cache| here::drive(&cache.drive)).filter(|drive| self.host && !drive.is_empty());
        let place = drive.map_or_else(|| format!("on {}", the_pc()), |drive| format!("on {drive}"));
        let yoru = match (known, used > 0) {
            (false, _) => String::new(),
            (true, true) => format!("Yoru {}", size(used)),
            (true, false) => "Nothing from Yoru yet".into(),
        };
        let Some(free) = free else { return format!("{yoru} {place}") };
        if !low {
            return joined([yoru, format!("{} free {place}", size(free))], " · ");
        }
        let name = match drive {
            None => capital(the_pc()),
            Some(path) if path.starts_with('/') => "The drive".into(),
            Some(drive) => capital(drive),
        };
        let clearable = size_in(self.sections.finished.iter().filter(|row| !row.kept && !row.pinned));
        let clear = when(clearable > 0, || format!(" Clear episodes you didn't keep to free {}.", size(clearable)));
        format!("{name} is running low on space: {} free.{clear}", size(free))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeKind {
    NotKept,
    Unfinished,
    Show,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FreeRow {
    pub kind: FreeKind,
    pub key: String,
    pub title: String,
    pub details: String,
    pub asks: String,
    pub rows: Vec<Row>,
}

impl FreeRow {
    pub fn enabled(&self) -> bool {
        !self.rows.is_empty()
    }
}

pub fn free_rows(sections: &Sections) -> Vec<FreeRow> {
    let finished = &sections.finished;
    let passing: Vec<Row> = finished.iter().filter(|row| !row.kept && !row.pinned).cloned().collect();
    let amount = |rows: &[Row]| format!("{} · {}", episode_count(episodes_in(rows)), size(size_in(rows)));
    let removes = |rows: &[Row]| format!("Remove {}", episode_count(episodes_in(rows)));
    let details = if !passing.is_empty() {
        amount(&passing)
    } else if finished.is_empty() {
        "Nothing finished to clear".into()
    } else if finished.iter().any(|row| !row.kept) {
        "Nothing to clear while it plays".into()
    } else {
        "Nothing to clear: the rest are kept".into()
    };
    let mut free = vec![FreeRow {
        kind: FreeKind::NotKept,
        key: "passing".into(),
        title: "Not kept".into(),
        details,
        asks: removes(&passing),
        rows: passing.clone(),
    }];
    let failed = sections.failed.iter().filter_map(|item| item.row());
    let started: Vec<&Row> =
        [&sections.held, &sections.ahead, &sections.half].into_iter().flatten().chain(failed).collect();
    let stays = |row: &&Row| row.kept || row.pinned;
    let held_back = started.iter().copied().chain(finished).filter(stays).chain(&sections.active);
    let staying: BTreeSet<&str> = held_back.map(|row| row.info_hash.as_str()).collect();
    let goes = |row: &&Row| !staying.contains(row.info_hash.as_str());
    let mut whole: Vec<Row> = started.into_iter().filter(goes).cloned().collect();
    if !whole.is_empty() {
        whole.extend(passing.iter().filter(goes).cloned());
        free.push(FreeRow {
            kind: FreeKind::Unfinished,
            key: "all".into(),
            title: "Not kept, unfinished too".into(),
            details: format!("{} so far", amount(&whole)),
            asks: "Clear all, unfinished too".into(),
            rows: whole,
        });
    }
    let mut shows: Vec<(String, String, Vec<Row>)> = Vec::new();
    for row in finished {
        let key = if row.anime_id != 0 { format!("a{}", row.anime_id) } else { row.info_hash.clone() };
        match shows.iter_mut().find(|(other, ..)| *other == key) {
            Some((.., rows)) => rows.push(row.clone()),
            None => {
                let title = if row.title.is_empty() { &row.name } else { &row.title };
                shows.push((key, title.clone(), vec![row.clone()]));
            }
        }
    }
    shows.sort_by_key(|(.., rows)| std::cmp::Reverse(size_in(rows)));
    free.extend(shows.into_iter().map(|(key, title, rows)| {
        let kept = match rows.iter().filter(|row| row.kept).count() {
            0 => String::new(),
            some if some == rows.len() => " · kept".into(),
            some => format!(" · {some} kept"),
        };
        let details = format!("{}{kept}", amount(&rows));
        let rows: Vec<Row> = rows.into_iter().filter(|row| !row.pinned).collect();
        FreeRow { kind: FreeKind::Show, key, title, details, asks: removes(&rows), rows }
    }));
    free
}

pub fn cleared_words(cleared: &Cleared) -> Result<String, String> {
    let what = if cleared.failed == 1 { "download couldn't" } else { "downloads couldn't" };
    match (cleared.failed, cleared.removed) {
        (0, 0) => Ok("Nothing was removed. What is left is kept or in use.".into()),
        (0, _) => Ok(format!("Freed {}", size(cleared.freed_bytes))),
        (failed, _) => Err(format!("{failed} {what} be removed. The rest are gone.")),
    }
}

pub const TIDY_CHOICES: [(Remove, &str); 3] =
    [(Remove::Never, "Leave it"), (Remove::KeepTwo, "After two"), (Remove::Now, "Right away")];

pub fn asks_before_tidy(from: Remove, to: Remove) -> bool {
    to != Remove::Never && (from == Remove::Never || (from == Remove::KeepTwo && to == Remove::Now))
}

pub fn watched_already_words(episodes: i64, bytes: i64) -> String {
    let what = if episodes == 1 { "episode is" } else { "episodes are" };
    format!("{episodes} watched {what} here already ({})", size(bytes))
}

pub fn asks_before_budget(from: i64, to: i64) -> bool {
    to < from
}

pub fn over_budget_words(budget: i64, episodes: i64, bytes: i64) -> (String, String) {
    let count = episode_count(episodes.max(0) as usize);
    (format!("Staying under {} deletes {count} ({}).", size(budget), size(bytes)), format!("Delete {count}"))
}

pub fn budget_choices(budget: i64, range: Option<&Range>) -> Vec<(i64, String)> {
    let fits = |value: &i64| range.is_none_or(|range| (range.min..=range.max).contains(value));
    let mut values: Vec<i64> = BUDGETS.iter().map(|value| value * GIGABYTE).filter(fits).collect();
    if budget != 0 && !values.contains(&budget) {
        values.push(budget);
        values.sort_unstable();
    }
    values.into_iter().map(|value| (value, size(value))).collect()
}

pub fn budget_in_use(cache: Option<&Cache>, sections: &Sections, budget: i64) -> (String, bool, f64) {
    let kept_out = || size_in(sections.finished.iter().filter(|row| !row.kept));
    let used = cache.map_or_else(kept_out, |cache| cache.bytes);
    if budget == 0 {
        return (format!("{} in use", size(used)), false, 0.);
    }
    let words = format!("{} in use of {}", size(used), size(budget));
    (words, used > budget, used as f64 / budget as f64 * 100.)
}

pub struct CustomBudget {
    low: f64,
    high: f64,
}

impl CustomBudget {
    pub fn new(range: &Range) -> Self {
        let share = |value: i64| value as f64 / GIGABYTE as f64 * 100.;
        Self { low: share(range.min).ceil() / 100., high: share(range.max).floor() / 100. }
    }

    pub fn start(budget: i64) -> String {
        when(budget > 0, || trimmed(budget as f64 / GIGABYTE as f64, 2))
    }

    pub fn limits(&self) -> String {
        format!("{} to {} GB", trimmed(self.low, 2), trimmed(self.high, 2))
    }

    pub fn read(&self, text: &str) -> Option<i64> {
        let value: f64 = text.trim().replacen(',', ".", 1).parse().ok()?;
        let fits = value.is_finite() && value >= self.low && value <= self.high;
        fits.then(|| rounded(value * GIGABYTE as f64))
    }
}

pub fn no_room_words(full: &Full, host: bool) -> Option<String> {
    let measured = !full.drive.is_empty() || full.free_bytes != 0;
    if !full.full && !measured {
        return None;
    }
    let drive = capital(if host { here::drive(&full.drive) } else { "the PC" });
    let first = if measured {
        format!("{drive} has only {} free. When that runs out, episodes stop loading.", size(full.free_bytes))
    } else {
        "Storage is full, so the next episodes aren't loaded ahead.".into()
    };
    let what = if full.watched == 1 { "the episode".into() } else { format!("the {} episodes", full.watched) };
    let watched =
        when(full.watched > 0, || format!(" Removing {what} you've watched here frees {}.", size(full.bytes)));
    Some(format!("{first}{watched}"))
}

pub fn remove_watched_label(watched: i64) -> String {
    if watched == 1 { "Remove watched episode".into() } else { format!("Remove {watched} watched") }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileRow {
    pub name: String,
    pub line: String,
    pub note: &'static str,
    pub missing: bool,
    pub unmatched: bool,
    pub play: String,
    pub change: &'static str,
}

pub fn file_row(file: &LocalFile) -> FileRow {
    let name = file.path.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
    let episode = if file.episode != 0 { format!("Episode {}", file.episode) } else { "no episode number".into() };
    let show = when(!file.show_title.is_empty(), || format!("{} · {episode}", file.show_title));
    let line = joined([show, size(file.size), file.resolution.clone(), file.release_group.clone()], " · ");
    let matched = file.anime_id != 0;
    let play = when(matched && file.episode != 0, || {
        if file.missing { "Find online".into() } else { format!("Play Ep {}", file.episode) }
    });
    let change = match (matched, file.episode != 0) {
        (false, _) => "Match",
        (true, true) => "Change match",
        (true, false) => "Set the episode",
    };
    let note = if file.outranked { "Play opens your other copy of this episode." } else { "" };
    FileRow { name, line, note, missing: file.missing, unmatched: !matched, play, change }
}

pub fn files_heading(total: i64) -> String {
    match total {
        0 => String::new(),
        1 => "1 file".into(),
        _ => format!("{total} files"),
    }
}

pub fn no_files_words(kind: LocalKind, local: Option<&Local>, host: bool) -> (&'static str, &'static str) {
    let none = local.is_some_and(|local| local.stats.files + local.stats.missing == 0);
    match kind {
        LocalKind::Unmatched if !none => ("Nothing needs a match", "Every file belongs to a show."),
        LocalKind::Missing if !none => ("No missing files", "The last scan found every file."),
        _ if local.is_some_and(|local| local.scanning) => {
            ("Scanning your folders", "Files show up here once the scan is done.")
        }
        _ if !host => ("No files scanned", "Folders are added on the computer Yoru runs on."),
        _ => ("No files scanned", "Add a folder in settings and run a scan to play anime you already have."),
    }
}

pub fn first_episode_text(file: &LocalFile) -> String {
    match (file.episode, file.anime_id) {
        (0, 0) => "1".into(),
        (0, _) => String::new(),
        (episode, _) => episode.to_string(),
    }
}

pub fn can_search(text: &str) -> bool {
    text.trim().len() >= 2
}

pub fn read_episode(text: &str) -> Option<i64> {
    text.trim().parse().ok().filter(|episode| *episode >= 1)
}

pub fn folder_words(folder: &Folder) -> Option<String> {
    if folder.files <= 1 {
        return None;
    }
    let which = if folder.first == folder.last {
        format!("all episode {}", folder.first)
    } else {
        format!("episodes {} to {}", folder.first, folder.last)
    };
    let stay = if folder.left == 1 { "stays" } else { "stay" };
    let left = when(folder.left > 0, || format!(" {} more {stay} as before.", folder.left));
    Some(format!("{} has {} files like this one, {which}.{left}", folder.folder, folder.files))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanTrouble {
    pub roots: BTreeSet<String>,
    pub lines: Vec<String>,
}

pub fn unread_words(folder: &str) -> String {
    format!("{folder} can't be read right now. Its files were left as they were.")
}

pub fn scan_trouble(scan: Option<&Scan>) -> ScanTrouble {
    let mut trouble = ScanTrouble::default();
    let Some(scan) = scan else { return trouble };
    let mut inside: Vec<&str> = Vec::new();
    let mut unsaved = false;
    for error in &scan.errors {
        let of_root = |root: &&String| error.strip_prefix(root.as_str()).is_some_and(|rest| rest.starts_with(": "));
        if let Some(root) = scan.roots.iter().find(of_root) {
            trouble.roots.insert(root.clone());
        } else if let Some(folder) = error.strip_suffix(UNREAD) {
            inside.push(folder);
        } else {
            unsaved = true;
        }
    }
    trouble.lines.extend(inside.iter().take(NAMED).map(|folder| unread_words(folder)));
    if inside.len() > NAMED {
        trouble.lines.push(format!("And {} more.", inside.len() - NAMED));
    }
    if unsaved {
        trouble.lines.push("The last scan could not be saved. Scan again.".into());
    }
    trouble
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewFolder {
    Nothing,
    AlreadyThere,
    Add(Vec<String>),
}

pub fn add_folder(roots: &[String], text: &str) -> NewFolder {
    let next = text.trim();
    let plain = |path: &str| path.trim_end_matches(['\\', '/']).to_string();
    if next.is_empty() {
        return NewFolder::Nothing;
    }
    if roots.iter().any(|root| plain(root) == plain(next)) {
        return NewFolder::AlreadyThere;
    }
    NewFolder::Add(roots.iter().cloned().chain([next.to_string()]).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Plain,
    Caution,
    Blocked,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReleaseRow {
    pub name: String,
    pub group: String,
    pub facts: Vec<String>,
    pub seeders: String,
    pub no_seeders: bool,
    pub current: bool,
    pub blocked: bool,
    pub badges: Vec<(Tone, String)>,
    pub reasons: Vec<String>,
    pub notes: String,
    pub long_notes: bool,
    pub comparisons: Vec<(String, String)>,
}

pub fn release_row(release: &Release, current: &str, downloading: bool) -> ReleaseRow {
    let named = &release.named;
    let codec = when(!named.codec.is_empty(), || {
        format!("{}{}", named.codec, if named.bit_depth == 10 { " 10-bit" } else { "" })
    });
    let facts = [
        named.resolution.clone(),
        named.source.clone(),
        codec,
        when(named.dual_audio, || "dual audio".into()),
        when(named.batch, || "batch".into()),
        size(release.torrent.size),
    ];
    let known = release.torrent.seeders_known;
    let seeders = match (known, release.torrent.seeders) {
        (false, _) => "peers unknown".into(),
        (true, 1) => "1 seeder".into(),
        (true, count) => format!("{count} seeders"),
    };
    let current = !current.is_empty() && release.torrent.info_hash == current;
    let curated = release.sea_dex_best || release.sea_dex_listed;
    let notes = when(curated, || release.sea_dex_notes.clone());
    let compare: &[String] = if curated { &release.sea_dex_compare } else { &[] };
    let label = |at: usize| if compare.len() > 1 { format!("Comparison {}", at + 1) } else { "Comparison".into() };
    let badges = [
        (current, Tone::Accent, if downloading { "Current" } else { "Playing" }),
        (release.sea_dex_best, Tone::Accent, "SeaDex"),
        (!release.sea_dex_best && release.sea_dex_listed, Tone::Plain, "SeaDex alt"),
        (curated && release.sea_dex_incomplete, Tone::Caution, "SeaDex incomplete"),
        (!release.playable, Tone::Caution, "Software transcode"),
        (!release.blocked.is_empty(), Tone::Blocked, release.blocked.as_str()),
    ];
    ReleaseRow {
        name: release.torrent.title.clone(),
        group: named.group.clone(),
        facts: facts.into_iter().filter(|fact| !fact.is_empty()).collect(),
        seeders,
        no_seeders: known && release.torrent.seeders == 0,
        current,
        blocked: !release.blocked.is_empty(),
        badges: badges.into_iter().filter(|(on, ..)| *on).map(|(_, tone, text)| (tone, text.into())).collect(),
        reasons: release.reasons.clone(),
        long_notes: notes.encode_utf16().count() > LONG_NOTES || notes.contains('\n'),
        notes,
        comparisons: compare.iter().enumerate().map(|(at, link)| (label(at), link.clone())).collect(),
    }
}

pub fn picker_heading(episode: i64, film: bool, downloading: bool) -> String {
    let then = match (downloading, film) {
        (true, _) => "Picking one downloads it instead of the current release.",
        (_, true) => "Picking one plays it now and keeps it for this film.",
        _ => "Picking one plays it now and keeps it for this episode.",
    };
    if film { format!("Best first. {then}") } else { format!("Episode {episode} · best first. {then}") }
}

pub fn pick_only_closes(row: &ReleaseRow, downloading: bool) -> bool {
    row.current && !downloading
}

pub fn read_search(text: &str) -> Search {
    match text.trim() {
        "" => Search::Usual,
        magnet if magnet.starts_with("magnet:") => Search::Magnet(magnet.into()),
        words => Search::Words(words.into()),
    }
}

pub fn search_button(text: &str, asked: &Search) -> (&'static str, bool) {
    match (read_search(text), asked) {
        (Search::Magnet(_), _) => ("Add", true),
        (Search::Words(_), _) => ("Search", true),
        (Search::Usual, Search::Usual) => ("Search again", true),
        (Search::Usual, _) => ("Show all", true),
    }
}

pub fn searching_words(asked: &Search) -> &'static str {
    match asked {
        Search::Magnet(_) => "Reading the magnet link…",
        Search::Words(_) => "Searching the sites…",
        Search::Usual => "Searching the sites… This can take up to a minute.",
    }
}

pub fn found_words(releases: &Releases, minutes: u64) -> String {
    let count = releases.results.len();
    let found = if count == 1 { "1 release found".into() } else { format!("{count} releases found") };
    if minutes == 0 { found } else { format!("{found} · {minutes} min ago") }
}

pub fn nothing_words(asked: &Search, answer: &Releases) -> (String, String) {
    let text = match asked {
        Search::Usual => {
            return ("No release found under any of the show's titles.".into(), site_trouble(&answer.problem));
        }
        Search::Words(text) | Search::Magnet(text) => text,
    };
    let Some(typed) = &answer.asked else {
        return (format!("Nothing found for “{text}”."), site_trouble(&answer.problem));
    };
    if !typed.problem.is_empty() {
        return (format!("Couldn't search for “{text}”."), site_trouble(&typed.problem));
    }
    let what = if typed.dropped > 0 { "episode" } else { "show" };
    let said = match typed.found {
        ..=0 => format!("Nothing found for “{text}”."),
        1 => format!("Found 1 release for “{text}”, but it doesn't fit this {what}."),
        found => format!("Found {found} releases for “{text}”, but none fit this {what}."),
    };
    (said, site_trouble(&answer.problem))
}

fn site_trouble(problem: &str) -> String {
    when(!problem.is_empty(), || format!("Not every site answered: {problem}."))
}

pub fn some_too_large(releases: &Releases) -> bool {
    releases.results.iter().any(|release| release.blocked == TOO_LARGE)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SavePhase {
    #[default]
    Queued,
    Waiting,
    Preparing,
    Saving,
    Stopped,
    Failed,
    Paused,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saving {
    pub anime_id: i64,
    pub episode: i64,
    pub smaller: bool,
    pub phase: SavePhase,
    pub done: i64,
    pub total: i64,
    pub bytes: i64,
    pub percent: Option<f64>,
    pub message: String,
    pub rate: f64,
    pub finishing: bool,
}

impl Saving {
    pub fn share(&self) -> f64 {
        if self.total == 0 { 0. } else { self.done as f64 / self.total as f64 }
    }

    fn percent_words(&self) -> String {
        when(self.done > 0, || format!("{}%", (self.share() * 100.).floor()))
    }

    fn time_left(&self) -> String {
        if self.phase != SavePhase::Saving || self.rate == 0. || self.done == 0 || self.total == 0 {
            return String::new();
        }
        let each = self.bytes as f64 / self.done as f64;
        time_left(each * (self.total as f64 - self.done as f64) / self.rate)
    }

    fn told(&self, otherwise: &str) -> String {
        if self.message.is_empty() { otherwise.into() } else { self.message.clone() }
    }

    pub fn words(&self, place: usize) -> String {
        let percent = self.percent_words();
        let said = match self.phase {
            SavePhase::Saving if self.finishing => "Finishing up".into(),
            SavePhase::Saving => format!("Saving · {}%", (self.share() * 100.).floor()),
            SavePhase::Preparing => "Getting it ready on the PC".into(),
            SavePhase::Waiting => {
                let there = self.percent.map(|percent| format!("{}%", percent.floor())).unwrap_or_default();
                joined([self.told("Waiting for the PC to download it"), there], " · ")
            }
            SavePhase::Paused if percent.is_empty() => "Paused".into(),
            SavePhase::Paused => format!("Paused at {percent}"),
            SavePhase::Stopped if self.message == OUT_OF_REACH => {
                "Can't reach the PC · carries on when it answers".into()
            }
            SavePhase::Stopped => {
                let wifi = self.message == WAITS_FOR_WIFI;
                let why = if wifi { "Waiting for Wi-Fi".into() } else { self.told("Stopped for now") };
                joined([why, when(!percent.is_empty(), || format!("{percent} saved"))], " · ")
            }
            SavePhase::Failed => format!("Couldn't save: {}", self.told("something went wrong")),
            SavePhase::Queued if place > 1 => format!("Waiting · {} in line", place_word(place)),
            SavePhase::Queued => "Next in line".into(),
        };
        joined([said, self.time_left()], " · ")
    }

    pub fn bar(&self) -> Option<f64> {
        match self.phase {
            SavePhase::Saving => Some(self.share() * 100.),
            SavePhase::Stopped | SavePhase::Paused if self.done > 0 => Some(self.share() * 100.),
            SavePhase::Waiting => self.percent,
            _ => None,
        }
    }

    pub fn cancel_words(&self) -> String {
        let lost = if self.bytes == 0 { "anything".into() } else { size(self.bytes) };
        format!("Cancel and lose {lost} saved so far?")
    }
}

pub fn saving_places(saving: &[Saving]) -> Vec<usize> {
    let mut place = 0;
    let counted = |one: &Saving| {
        let waits = one.phase == SavePhase::Queued;
        place += usize::from(waits);
        if waits { place } else { 0 }
    };
    saving.iter().map(counted).collect()
}

pub fn ask_pc_again_after(saving: usize, unaired: bool) -> i64 {
    if unaired { 300_000 } else { (saving as i64 * 2000).max(20_000) }
}

pub fn start_again_after(tries: u32) -> Option<i64> {
    (tries < 3).then(|| 5000 * 6_i64.pow(tries))
}

pub fn watched_to_end(position: f64, duration: f64, rule: &str, endings: &[f64]) -> bool {
    if duration <= 0. {
        return false;
    }
    if let Some(share) = rule.trim().parse::<f64>().ok().filter(|share| *share > 0. && *share <= 1.) {
        return position / duration >= share;
    }
    let ending = endings.iter().copied().fold(f64::INFINITY, f64::min);
    let known = rule == "ed" && ending >= duration * 0.7 && ending < duration;
    position >= if known { ending } else { duration * 0.9 }
}

pub fn tidies_away(watched: bool, watched_at: i64, now: i64) -> bool {
    watched && now.saturating_sub(watched_at) >= DAY
}

pub fn hides_saved_title(has_name: bool, spoiler: bool, until_watched: bool, through: f64) -> bool {
    has_name && spoiler && if until_watched { through < 0.9 } else { through == 0. }
}

pub fn usual_size(sizes: &[i64]) -> Option<i64> {
    let mut sizes = sizes.to_vec();
    sizes.sort_unstable();
    sizes.get(sizes.len() / 2).copied()
}

pub fn ready_to_save<'a>(up_next: &'a [Shelved], have: &BTreeSet<(i64, i64)>) -> Vec<(&'a Shelved, i64)> {
    let next = |show: &'a Shelved| {
        let resumed = show.resume.as_ref().and_then(|resume| resume.episode);
        (show, resumed.unwrap_or(show.progress.saturating_add(1)))
    };
    let fits = |(show, episode): &(&Shelved, i64)| {
        !have.contains(&(show.id, *episode))
            && show.episodes.is_none_or(|total| *episode <= total)
            && show.next_episode.is_none_or(|next| *episode < next)
    };
    up_next.iter().map(next).filter(fits).take(READY_SHOWS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> String {
        value.to_string()
    }

    #[test]
    fn a_big_drive_with_room_is_not_running_low() {
        let (hidden, sections) = (BTreeSet::new(), Sections::default());
        let card = |free: i64, total: i64| {
            let drive = text("C:");
            let (free_bytes, total_bytes) = (Some(free * GIGABYTE), Some(total * GIGABYTE));
            let cache = Cache { drive, free_bytes, total_bytes, ..Cache::default() };
            let (hidden, sections) = (&hidden, &sections);
            Space { cache: Some(&cache), items: None, hidden, sections, short: None, host: true }.card().unwrap()
        };
        assert!(!card(42, 500).low && !card(180, 2000).low && !card(20, 128).low);
        let low = card(8, 500);
        assert!(low.low);
        assert_eq!(low.line, "C: is running low on space: 8.0 GB free.");
    }

    #[test]
    fn what_downloads_now_is_not_offered_to_clear() {
        let row = |hash: &str| Row {
            download: Download { info_hash: text(hash), bytes_on_disk: 100, total_bytes: 200, ..Download::default() },
            ..Row::default()
        };
        let running = Sections { active: vec![row("a")], ..Sections::default() };
        assert!(free_rows(&running).iter().all(|row| row.kind != FreeKind::Unfinished));
        let both = Sections { active: vec![row("a")], held: vec![row("a"), row("b")], ..Sections::default() };
        let all = free_rows(&both);
        let left = all.iter().find(|row| row.kind == FreeKind::Unfinished).unwrap();
        assert_eq!(left.rows.iter().map(|row| row.info_hash.as_str()).collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn a_custom_budget_stays_in_range() {
        let custom = CustomBudget::new(&Range { min: GIGABYTE, max: 100 * GIGABYTE + 7, off: false });
        assert_eq!(custom.limits(), "1 to 100 GB");
        assert_eq!(custom.read(" 7,5 "), Some(7 * GIGABYTE + GIGABYTE / 2));
        for bad in ["", "0.9", "101", "inf", "NaN", "7,5,1", "ten"] {
            assert_eq!(custom.read(bad), None, "{bad}");
        }
        assert_eq!(CustomBudget::start(GIGABYTE * 5 / 2), "2.5");
    }

    #[test]
    fn an_odd_budget_joins_the_choices() {
        let labels = |budget| budget_choices(budget, None).into_iter().map(|(_, label)| label).collect::<Vec<_>>();
        assert_eq!(labels(0), ["5.0 GB", "10.0 GB", "20.0 GB", "40.0 GB", "80.0 GB"]);
        assert_eq!(labels(7 * GIGABYTE)[1], "7.0 GB");
        let range = Range { min: GIGABYTE, max: 30 * GIGABYTE, off: false };
        assert_eq!(budget_choices(0, Some(&range)).len(), 3);
    }

    #[test]
    fn a_folder_is_added_once() {
        let roots = [text("D:\\Anime\\")];
        assert_eq!(add_folder(&roots, " D:\\Anime "), NewFolder::AlreadyThere);
        assert_eq!(add_folder(&roots, "  "), NewFolder::Nothing);
        assert_eq!(add_folder(&roots, "E:\\"), NewFolder::Add(vec![roots[0].clone(), text("E:\\")]));
    }

    #[test]
    fn scan_errors_are_sorted() {
        let unread = |name: &str| format!("{name}{UNREAD}");
        let errors = vec![text("D:\\A: gone"), unread("x"), unread("y"), unread("z"), unread("w"), text("disk")];
        let scan = Scan { roots: vec![text("D:\\A")], errors, ..Scan::default() };
        let trouble = scan_trouble(Some(&scan));
        assert!(trouble.roots.contains("D:\\A"));
        assert_eq!(trouble.lines.len(), 5);
        assert_eq!(trouble.lines[3], "And 1 more.");
    }

    #[test]
    fn a_search_box_knows_a_magnet() {
        assert_eq!(read_search(" magnet:?xt=1 "), Search::Magnet(text("magnet:?xt=1")));
        assert_eq!(search_button("", &Search::Words(text("a"))), ("Show all", true));
        assert_eq!(search_button(" ", &Search::Usual), ("Search again", true));
        assert_eq!(found_words(&Releases::default(), 0), "0 releases found");
        assert_eq!(found_words(&Releases::default(), 4), "0 releases found · 4 min ago");
    }

    #[test]
    fn an_ending_counts_as_watched() {
        assert!(watched_to_end(1300., 1440., "ed", &[1290.]));
        assert!(!watched_to_end(1200., 1440., "ed", &[600.]));
        assert!(watched_to_end(720., 1440., "0.5", &[]));
        assert!(!watched_to_end(10., 0., "0.5", &[]));
    }

    #[test]
    fn what_to_save_next_is_out_and_not_here_yet() {
        let show = |id, progress| Shelved { id, progress, episodes: Some(12), ..Shelved::default() };
        let shows = [
            show(1, 3),
            show(2, 4),
            show(3, 12),
            Shelved { next_episode: Some(7), ..show(4, 6) },
            Shelved { next_episode: Some(7), ..show(5, 5) },
        ];
        let ready = ready_to_save(&shows, &BTreeSet::from([(2, 5)]));
        assert_eq!(ready.iter().map(|(show, episode)| (show.id, *episode)).collect::<Vec<_>>(), [(1, 4), (5, 6)]);
        assert_eq!((usual_size(&[]), usual_size(&[9, 1, 5])), (None, Some(5)));
    }

    #[test]
    fn only_queued_saves_have_a_place() {
        let of = |phase| Saving { phase, ..Saving::default() };
        let saving = [of(SavePhase::Saving), of(SavePhase::Queued), of(SavePhase::Paused), of(SavePhase::Queued)];
        assert_eq!(saving_places(&saving), [0, 1, 0, 2]);
        assert_eq!(saving[3].words(2), "Waiting · 2nd in line");
        assert_eq!(start_again_after(2), Some(180_000));
        assert_eq!(start_again_after(3), None);
    }
}
