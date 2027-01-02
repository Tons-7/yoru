use super::schedule::Clock;
use crate::server::library::{Counts, Shelf, Shelved};
use crate::server::shows::ListStatus;

pub const PER_PAGE: usize = 60;
pub const DEFAULT_SORT: &str = "watched";

pub const STATUSES: [ListStatus; 6] = [
    ListStatus::Current,
    ListStatus::Planning,
    ListStatus::Repeating,
    ListStatus::Paused,
    ListStatus::Completed,
    ListStatus::Dropped,
];

pub const SORTS: [(&str, &str); 6] = [
    ("watched", "Last watched"),
    ("new", "New episodes first"),
    ("added", "Date added"),
    ("title", "Title A to Z"),
    ("score", "Your score"),
    ("airing", "Airing next"),
];

const HEADER_SORTS: [(&str, &str); 3] =
    [("progress", "Progress"), ("status", "Status"), ("updated", "Recently updated")];

pub const FORMATS: [(&str, &str); 5] =
    [("TV", "TV"), ("MOVIE", "Films"), ("OVA", "OVA"), ("ONA", "ONA"), ("SPECIAL", "Specials")];

pub const SEASONS: [(&str, &str); 4] =
    [("WINTER", "Winter"), ("SPRING", "Spring"), ("SUMMER", "Summer"), ("FALL", "Fall")];

pub fn grouped(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::from(if n < 0 { "-" } else { "" });
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

pub fn tenths(n: f64) -> String {
    let halfway = (n * 4.) % 2. != 0. && (n * 4.) % 1. == 0.;
    if halfway { format!("{:.1}", (n * 10. + 0.5).floor() / 10.) } else { format!("{n:.1}") }
}

pub fn count_of(n: i64, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn eps(n: i64) -> String {
    format!("{} {}", grouped(n), if n == 1 { "ep" } else { "eps" })
}

pub fn clock_time(seconds: f64) -> String {
    let total = if seconds.is_finite() { seconds.max(0.) as i64 } else { 0 };
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}

pub fn episode_count(airing: Option<&str>, aired: Option<i64>, total: Option<i64>) -> Option<String> {
    let word = |n: i64| format!("{n} {}", if n == 1 { "ep" } else { "eps" });
    let some = |n: Option<i64>| n.filter(|n| *n != 0);
    match (some(aired), some(total)) {
        (Some(aired), Some(total)) if airing == Some("RELEASING") && aired < total => {
            Some(format!("{aired}/{total} eps"))
        }
        (aired, total) => total.or(aired).map(word),
    }
}

pub fn episode_span(numbers: &[i64]) -> String {
    let mut sorted = numbers.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    if let [only] = sorted[..] {
        return format!("Episode {only}");
    }
    let runs: Vec<_> = sorted.chunk_by(|a, b| *b == a + 1).collect();
    if runs.len() > 4 {
        return format!("{} episodes", sorted.len());
    }
    let words = runs.iter().map(|run| match run {
        [first, .., last] => format!("{first}–{last}"),
        _ => run.first().map(i64::to_string).unwrap_or_default(),
    });
    format!("Episodes {}", words.collect::<Vec<_>>().join(", "))
}

pub fn score_text(score: i64) -> String {
    if score % 10 == 0 { (score / 10).to_string() } else { tenths(score as f64 / 10.) }
}

pub fn score_word(score: i64) -> &'static str {
    const WORDS: [&str; 10] =
        ["Appalling", "Horrible", "Very bad", "Bad", "Average", "Fine", "Good", "Very good", "Great", "Masterpiece"];
    if score <= 0 { "" } else { WORDS[(score / 10 - 1).clamp(0, 9) as usize] }
}

pub fn person_name(name: &str) -> String {
    match name.split(", ").collect::<Vec<_>>()[..] {
        [last, first] if !last.is_empty() && !first.is_empty() => format!("{first} {last}"),
        _ => name.into(),
    }
}

pub fn time_left(position: f64, duration: Option<f64>) -> String {
    let Some(duration) = duration.filter(|length| *length > 0.) else { return "Partly watched".into() };
    let seconds = (duration - position).max(0.);
    let minutes = (seconds / 60.).round() as i64;
    match (minutes / 60, minutes % 60) {
        _ if seconds < 60. => "Under a minute left".into(),
        (0, m) => format!("{m} min left"),
        (h, 0) => format!("{h} h left"),
        (h, m) => format!("{h} h {m} min left"),
    }
}

pub fn is_film(format: Option<&str>, episodes: Option<i64>) -> bool {
    format.is_some_and(|format| format.eq_ignore_ascii_case("MOVIE")) && episodes.unwrap_or(1) <= 1
}

pub fn play_label(episode: i64, started: bool, film: bool) -> String {
    let verb = if started { "Resume" } else { "Play" };
    if film { verb.into() } else { format!("{verb} Ep {episode}") }
}

pub fn format_name(format: Option<&str>) -> String {
    match format.unwrap_or_default() {
        "TV_SHORT" => "TV short".into(),
        "MOVIE" => "Film".into(),
        "SPECIAL" => "Special".into(),
        "MUSIC" => "Music".into(),
        other => other.replace('_', " "),
    }
}

pub fn part_name(format: Option<&str>) -> &'static str {
    match format.unwrap_or_default() {
        "MOVIE" => "film",
        "" | "TV" | "TV_SHORT" => "season",
        _ => "part",
    }
}

pub fn colour(hex: &str) -> Option<[u8; 3]> {
    let digits = hex.strip_prefix('#').filter(|d| d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit()))?;
    let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

pub fn readable(colour: [u8; 3]) -> [u8; 3] {
    let mut mixed = colour.map(f64::from);
    for _ in 0..8 {
        let [r, g, b] = mixed;
        if (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255. >= 0.6 {
            break;
        }
        mixed = mixed.map(|part| part + (255. - part) * 0.25);
    }
    mixed.map(|part| part.round() as u8)
}

pub fn status_label(status: Option<ListStatus>) -> &'static str {
    match status {
        Some(ListStatus::Current) => "Watching",
        Some(ListStatus::Planning) => "Plan to watch",
        Some(ListStatus::Repeating) => "Rewatching",
        Some(ListStatus::Paused) => "On hold",
        Some(ListStatus::Completed) => "Completed",
        Some(ListStatus::Dropped) => "Dropped",
        _ => "",
    }
}

pub fn status_word(status: Option<ListStatus>) -> &'static str {
    match status_label(status) {
        "" => "Not in a list",
        word => word,
    }
}

pub fn count_for(counts: &Counts, status: Option<ListStatus>, favourites: bool) -> i64 {
    let (all, each) =
        if favourites { (counts.favourites, &counts.favourite_statuses) } else { (counts.total, &counts.statuses) };
    status.map_or(all, |status| each.get(status.word()).copied().unwrap_or(0))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub status: Option<ListStatus>,
    pub label: &'static str,
    pub count: Option<i64>,
}

pub fn tabs(counts: Option<&Counts>, favourites: bool) -> Vec<Tab> {
    let tab = |status: Option<ListStatus>| Tab {
        status,
        label: if status.is_none() { "All" } else { status_label(status) },
        count: counts.map(|counts| count_for(counts, status, favourites)),
    };
    std::iter::once(None).chain(STATUSES.map(Some)).map(tab).collect()
}

pub fn sort_label(sort: &str) -> &'static str {
    SORTS.iter().chain(&HEADER_SORTS).find(|(value, _)| *value == sort).map_or("Last watched", |(_, label)| label)
}

pub fn sorts_with(sort: &str) -> Vec<(String, &'static str)> {
    let mut sorts: Vec<_> = SORTS.iter().map(|(value, label)| (value.to_string(), *label)).collect();
    if !SORTS.iter().any(|(value, _)| *value == sort) {
        sorts.push((sort.into(), sort_label(sort)));
    }
    sorts
}

pub fn sorts_upward(sort: &str) -> bool {
    matches!(sort, "title" | "status")
}

pub fn year_choices(known: &[i64], this_year: i64) -> Vec<i64> {
    if known.is_empty() { (1981..=this_year + 1).rev().collect() } else { known.to_vec() }
}

pub fn whole_list() -> Shelf {
    Shelf { sort: DEFAULT_SORT.into(), ..Shelf::default() }
}

pub fn filter_count(shelf: &Shelf) -> usize {
    let picked = shelf.formats.len() + shelf.seasons.len() + shelf.years.len() + shelf.genres.len();
    picked + usize::from(shelf.airing) + usize::from(shelf.on_disk)
}

pub fn clear_filters(shelf: &Shelf) -> Shelf {
    Shelf { status: shelf.status, text: shelf.text.clone(), sort: shelf.sort.clone(), ..Shelf::default() }
}

pub fn search_whole_list(shelf: &Shelf) -> Shelf {
    Shelf { status: None, ..clear_filters(shelf) }
}

pub fn in_sections(shelf: &Shelf, grid: bool) -> bool {
    grid && shelf.status.is_none() && shelf.text.is_empty() && !shelf.favourites && filter_count(shelf) == 0
}

pub fn sections(counts: &Counts) -> Vec<(ListStatus, i64)> {
    let all = STATUSES.iter().map(|status| (*status, count_for(counts, Some(*status), false)));
    all.filter(|(_, count)| *count > 0).collect()
}

pub fn columns(width: f32) -> usize {
    match width {
        2200.0.. => 10,
        1800.0.. => 8,
        1280.0.. => 7,
        1024.0.. => 6,
        768.0.. => 5,
        640.0.. => 4,
        _ => 3,
    }
}

pub fn per_page(columns: usize) -> usize {
    let columns = columns.max(1);
    columns * ((2 * PER_PAGE + columns) / (2 * columns)).max(1)
}

pub fn last_page(page: i64, total: i64, per_page: i64) -> i64 {
    page.max((total + per_page.max(1) - 1) / per_page.max(1))
}

pub fn page_to_show(page: i64, total: i64, per_page: i64) -> i64 {
    last_page(1, total, per_page).min(page - 1).max(1)
}

pub fn shows_line(total: i64) -> String {
    format!("{} {}", grouped(total), if total == 1 { "show" } else { "shows" })
}

pub fn matches_line(total: i64) -> String {
    format!("{} {}", grouped(total), if total == 1 { "show matches" } else { "shows match" })
}

pub fn filter_button(shelf: &Shelf, counts: Option<&Counts>) -> String {
    let label = shelf.status.map_or("All", |status| status_label(Some(status)));
    match (filter_count(shelf), counts) {
        (0, None) => label.into(),
        (0, Some(counts)) => format!("{label} · {}", count_for(counts, shelf.status, shelf.favourites)),
        (n, _) => format!("{label} · {}", count_of(n as i64, "filter")),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name {
    pub name: String,
    pub season: Option<String>,
}

fn is_mark(word: &str) -> bool {
    matches!(word, "-" | "–" | "—" | ":" | "|")
}

fn small_number(digits: &str) -> Option<u32> {
    let fits = (1..=2).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
    if fits { digits.parse().ok().filter(|n| *n > 0) } else { None }
}

fn place_in(words: &[&str], word: &str) -> Option<u32> {
    words.iter().position(|known| *known == word).map(|at| at as u32 + 1)
}

fn cardinal(word: &str) -> Option<u32> {
    small_number(word)
        .or_else(|| place_in(&["i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"], word))
        .or_else(|| place_in(&["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"], word))
}

fn ordinal(word: &str) -> Option<u32> {
    let digits = ["st", "nd", "rd", "th"].iter().find_map(|end| word.strip_suffix(end));
    digits.and_then(small_number).or_else(|| {
        place_in(&["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"], word)
    })
}

fn kind(word: &str) -> Option<&'static str> {
    Some(match word {
        "season" => "Season",
        "stage" => "Stage",
        "part" => "Part",
        "cour" => "Cour",
        _ => return None,
    })
}

fn numbered(first: &str, second: &str) -> Option<(&'static str, u32)> {
    let after = kind(first).zip(cardinal(second));
    after.or_else(|| kind(second).zip(ordinal(first)))
}

fn season_words(raw: &[&str]) -> Option<String> {
    let lower = raw.iter().map(|word| {
        let word = word.to_lowercase();
        word.strip_suffix([':', ',']).map(str::to_string).unwrap_or(word)
    });
    let words: Vec<String> = lower.filter(|word| !word.is_empty() && !is_mark(word)).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (the, words) = match words[..] {
        ["the", ref rest @ ..] => (true, rest),
        _ => (false, &words[..]),
    };
    let (head, rest, may_have_part) = match words {
        ["movie"] => return Some("Movie".into()),
        ["movie", n] => return cardinal(n).map(|n| format!("Movie {n}")),
        ["movie", ..] => return None,
        [n @ ("ii" | "iii" | "iv")] if !the => return cardinal(n).map(|n| format!("Season {n}")),
        ["final", word @ ("season" | "stage"), rest @ ..] => (format!("Final {}", kind(word)?), rest, true),
        [first, second, rest @ ..] if !the => {
            let (kind, n) = numbered(first, second)?;
            (format!("{kind} {n}"), rest, matches!(kind, "Season" | "Stage"))
        }
        _ => return None,
    };
    match rest {
        [] => Some(head),
        [first, second] if may_have_part => {
            let (kind, n) = numbered(first, second).filter(|(kind, _)| matches!(*kind, "Part" | "Cour"))?;
            Some(format!("{head} {kind} {n}"))
        }
        _ => None,
    }
}

fn counts_something_else(word: &str) -> bool {
    let word = word.to_lowercase();
    let word = word.strip_suffix('.').unwrap_or(&word);
    matches!(word, "act" | "arc" | "chapter" | "volume" | "vol" | "episode")
}

fn front_name(words: &[&str]) -> Option<String> {
    let kept = words.iter().rposition(|word| !is_mark(word)).map_or(0, |at| at + 1);
    let joined = words[..kept].join(" ");
    let name = joined.strip_suffix(':').map_or(joined.as_str(), str::trim_end);
    let fits = name.encode_utf16().count() >= 2 && name.chars().any(char::is_alphanumeric);
    (fits && name.to_lowercase() != "the").then(|| name.to_string())
}

pub fn split_season(title: &str) -> Name {
    let words: Vec<&str> = title.split_whitespace().collect();
    for at in 1..words.len() {
        let Some(season) = season_words(&words[at..]) else { continue };
        let last = at == words.len() - 1;
        if last && counts_something_else(words[at - 1]) && !words[at].eq_ignore_ascii_case("movie") {
            continue;
        }
        if let Some(name) = front_name(&words[..at]) {
            return Name { name, season: Some(season) };
        }
    }
    Name { name: title.trim().into(), season: None }
}

pub fn season_of(title: &str, format: Option<&str>) -> Name {
    let split = split_season(title);
    let film = split.season.is_none() && format == Some("MOVIE");
    Name { season: if film { Some("Movie".into()) } else { split.season }, ..split }
}

pub fn aired_of(
    total: Option<i64>,
    next: Option<i64>,
    next_at: Option<i64>,
    airing: Option<&str>,
    now: i64,
) -> Option<i64> {
    let next = next.filter(|n| *n != 0);
    if next.is_some() && next_at.is_some_and(|at| at != 0 && at <= now) {
        return next;
    }
    if airing == Some("NOT_YET_RELEASED") {
        return Some(0);
    }
    next.map(|n| n - 1).or(total)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub aired: Option<i64>,
    pub watched: i64,
    pub next: Option<i64>,
    pub waiting: Option<i64>,
    pub done: bool,
    pub percent: f64,
    pub lead: String,
    pub tail: Option<String>,
    pub fresh: bool,
}

pub fn progress(item: &Shelved, clock: &Clock) -> Progress {
    let now = clock.now();
    let some = |n: Option<i64>| n.filter(|n| *n != 0);
    let airing = item.airing.as_deref();
    let total = some(item.episodes);
    let aired = aired_of(item.episodes, item.next_episode, item.next_airing_at, airing, now);
    let watched = item.progress.max(0);
    let finished = total.is_some_and(|total| watched >= total) && airing != Some("RELEASING");
    let film = item.format.as_deref() == Some("MOVIE");
    let counted = |word: &str, size: Option<i64>| match some(size) {
        Some(size) if !film => format!("{word} · {}", eps(size)),
        _ => word.into(),
    };
    let base = Progress { aired, watched, ..Progress::default() };
    if item.status == Some(ListStatus::Completed) || finished {
        return Progress { done: true, percent: 100., lead: counted("Done", total.or(Some(watched))), ..base };
    }
    let percent = some(aired).map_or(0., |aired| (watched as f64 / aired as f64 * 100.).min(100.));
    let upcoming = watched + 1;
    let out = aired.is_none_or(|aired| upcoming <= aired);
    let base = Progress { next: out.then_some(upcoming), waiting: (!out).then_some(upcoming), percent, ..base };
    let active = matches!(item.status, Some(ListStatus::Current | ListStatus::Repeating));
    if watched == 0 && !active && out {
        return Progress { lead: counted("Not started", total.or(aired)), ..base };
    }
    let base = Progress { lead: format!("Ep {upcoming} next"), ..base };
    if !out {
        let when = item.next_airing_at.filter(|at| *at > now).map(|at| format!("out {}", clock.out_day(at)));
        return Progress { tail: when.or(Some("not out yet".into())), ..base };
    }
    let new = aired.map_or(0, |aired| aired - watched);
    if airing == Some("RELEASING") && new > 0 {
        return Progress { tail: Some(format!("{} new", grouped(new))), fresh: true, ..base };
    }
    let left = total.or(aired).map_or(0, |size| size - watched);
    Progress { tail: (left > 0).then(|| format!("{} left", grouped(left))), ..base }
}

impl Progress {
    pub fn count(&self, item: &Shelved) -> String {
        match item.episodes.or(self.aired) {
            Some(total) => format!("{} / {total}", self.watched),
            None => format!("{} / ?", self.watched),
        }
    }

    pub fn last_watched(&self, item: &Shelved, clock: &Clock) -> String {
        let when = item.resume.as_ref().and_then(|resume| clock.last_watched(resume.last_played));
        when.unwrap_or_else(|| if self.done || self.watched > 0 { "·".into() } else { "Never".into() })
    }

    pub fn plus_one_hint(&self) -> Option<String> {
        match (self.done, self.waiting) {
            (true, _) => None,
            (_, Some(episode)) => Some(format!("Episode {episode} isn't out yet")),
            _ => Some(format!("Mark episode {} watched", self.watched + 1)),
        }
    }
}

pub fn status_after(item: &Shelved, target: i64) -> Option<ListStatus> {
    let total = item.episodes.unwrap_or(0);
    let done = item.status == Some(ListStatus::Completed);
    match target > item.progress {
        true if total > 0 && target >= total => Some(ListStatus::Completed),
        true if done || item.status == Some(ListStatus::Repeating) => item.status,
        true => Some(ListStatus::Current),
        false if done => Some(ListStatus::Current),
        false => item.status,
    }
}

pub fn marked_words(before: i64, episode: i64, title: &str, film: bool) -> String {
    let from = before + 1;
    if film {
        format!("Marked {title} watched")
    } else if from < episode {
        format!("Marked episodes {from} to {episode} of {title} watched")
    } else {
        format!("Marked episode {episode} of {title} watched")
    }
}

pub fn removed_words(item: &Shelved) -> String {
    match (item.status, item.favourite) {
        (None, _) => format!("Removed {} from favourites", item.title),
        (_, true) => format!("Removed {} from your list. It's still a favourite.", item.title),
        _ => format!("Removed {} from your list", item.title),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    SearchWholeList,
    SearchAniList,
    ClearFilters,
    AllOfStatus(ListStatus),
    GoToWatching,
    WholeList,
    Browse,
    ConnectTracker,
}

impl Step {
    pub fn label(self) -> String {
        match self {
            Self::SearchWholeList => "Search your whole list".into(),
            Self::SearchAniList => "Search AniList".into(),
            Self::ClearFilters | Self::WholeList => "Show all".into(),
            Self::AllOfStatus(status) => format!("Show all of {}", status_label(Some(status))),
            Self::GoToWatching => "Go to Watching".into(),
            Self::Browse => "Browse anime".into(),
            Self::ConnectTracker => "Connect AniList".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Empty {
    pub title: String,
    pub hint: String,
    pub steps: Vec<Step>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tracker<'a> {
    Unknown,
    Missing,
    AniList,
    Other { name: &'a str, syncs: bool },
}

fn nothing_with(status: ListStatus) -> (&'static str, &'static str) {
    match status {
        ListStatus::Current => ("Nothing you're watching", "Shows you start go here."),
        ListStatus::Planning => ("Nothing planned", "Press the bookmark on a show and pick Planning."),
        ListStatus::Repeating => ("Nothing you're rewatching", "Pick Rewatching on a finished show to watch it again."),
        ListStatus::Paused => ("Nothing on hold", "Shows you pause go here."),
        ListStatus::Completed => ("Nothing completed yet", "Shows you finish go here."),
        ListStatus::Dropped => ("Nothing dropped", "Shows you stop watching go here."),
        ListStatus::Other => ("Nothing here", "Tag a show with this status and it will appear here."),
    }
}

pub fn empty(shelf: &Shelf, counts: Option<&Counts>, tracker: Tracker) -> Empty {
    let say = |title: &str, hint: &str, steps: &[Step]| Empty {
        title: title.into(),
        hint: hint.into(),
        steps: steps.to_vec(),
    };
    let filtered = filter_count(shelf) > 0;
    let label = status_label(shelf.status);
    match (!shelf.text.is_empty(), filtered, shelf.favourites, shelf.status) {
        (true, false, false, None) => {
            say("No match in your list", "Try another spelling, or search all of AniList.", &[Step::SearchAniList])
        }
        (true, filtered, favourites, status) => {
            let title = match status {
                Some(_) if !filtered && !favourites => format!("No match in {label}"),
                None if !filtered => "No match in your favourites".into(),
                _ => "No match with these filters".into(),
            };
            say(&title, "", &[Step::SearchWholeList, Step::SearchAniList])
        }
        (_, true, ..) => say("No shows match these filters", "", &[Step::ClearFilters]),
        (_, _, true, Some(status)) => say(
            &format!("No favourites in {label}"),
            "Favourites only is on, so the rest of this status is hidden.",
            &[Step::AllOfStatus(status)],
        ),
        (_, _, true, None) => say("No favourites yet", "Press the heart on a show to keep it here.", &[Step::Browse]),
        (_, _, _, Some(status)) => {
            let (title, hint) = nothing_with(status);
            let count = |of| counts.map_or(0, |counts| count_for(counts, of, false));
            let step = if status != ListStatus::Current && count(Some(ListStatus::Current)) > 0 {
                Step::GoToWatching
            } else if count(None) > 0 {
                Step::WholeList
            } else {
                Step::Browse
            };
            say(title, hint, &[step])
        }
        _ => match tracker {
            Tracker::Missing => say(
                "Nothing here yet",
                "Connect AniList to bring your list in, or browse and add shows yourself.",
                &[Step::ConnectTracker, Step::Browse],
            ),
            Tracker::AniList => say(
                "Nothing here yet",
                "Browse and add shows, or bring your tracker's list in from Settings.",
                &[Step::Browse],
            ),
            Tracker::Other { name, syncs: true } => say(
                "Nothing here yet",
                &format!("Browse and add shows. Your {name} list comes in by itself."),
                &[Step::Browse],
            ),
            _ => say("Nothing here yet", "Browse and add shows.", &[Step::Browse]),
        },
    }
}

pub const PAGE_REMOVED: &str = "Everything on this page was removed.";

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    fn clock() -> Clock {
        Clock { now_millis: 1_798_545_600_000, zone: TimeZone::UTC, hour24: false }
    }

    fn split(title: &str) -> (String, Option<String>) {
        let name = split_season(title);
        (name.name, name.season)
    }

    #[test]
    fn seasons_leave_the_title() {
        let told = |name: &str, season: &str| (name.to_string(), Some(season.to_string()));
        assert_eq!(split("Attack on Titan: The Final Season Part 2"), told("Attack on Titan", "Final Season Part 2"));
        assert_eq!(split("Boku no Hero Academia 7th Season"), told("Boku no Hero Academia", "Season 7"));
        assert_eq!(split("Overlord IV"), told("Overlord", "Season 4"));
        assert_eq!(split("Sound! Euphonium 3").1, None);
        assert_eq!(split("Vol. II").1, None);
        assert_eq!(season_of("Akira", Some("MOVIE")).season.as_deref(), Some("Movie"));
    }

    #[test]
    fn progress_says_what_is_next() {
        let mut item = Shelved {
            episodes: Some(12),
            progress: 3,
            status: Some(ListStatus::Current),
            airing: Some("RELEASING".into()),
            next_episode: Some(6),
            next_airing_at: Some(clock().now() + 86_400),
            ..Shelved::default()
        };
        let told = progress(&item, &clock());
        assert_eq!((told.lead.as_str(), told.tail.as_deref(), told.fresh), ("Ep 4 next", Some("2 new"), true));
        item.progress = 5;
        let told = progress(&item, &clock());
        assert_eq!((told.tail.as_deref(), told.waiting), (Some("out tomorrow"), Some(6)));
        assert_eq!(told.plus_one_hint().unwrap(), "Episode 6 isn't out yet");
        item.status = Some(ListStatus::Completed);
        assert_eq!(progress(&item, &clock()).lead, "Done · 12 eps");
    }

    #[test]
    fn the_last_episode_completes_a_show() {
        let mut item = Shelved { episodes: Some(12), progress: 11, ..Shelved::default() };
        assert_eq!(status_after(&item, 12), Some(ListStatus::Completed));
        assert_eq!(status_after(&item, 5), None);
        item.status = Some(ListStatus::Completed);
        assert_eq!(status_after(&item, 5), Some(ListStatus::Current));
    }

    #[test]
    fn a_page_holds_whole_rows() {
        assert_eq!([3, 5, 7, 8, 10].map(per_page), [60, 60, 63, 64, 60]);
        assert_eq!(page_to_show(4, 70, 60), 2);
        assert_eq!(page_to_show(2, 0, 60), 1);
    }

    #[test]
    fn an_empty_list_says_the_way_out() {
        let mut shelf = Shelf { text: "x".into(), ..whole_list() };
        assert_eq!(empty(&shelf, None, Tracker::Unknown).steps, [Step::SearchAniList]);
        shelf.status = Some(ListStatus::Paused);
        assert_eq!(empty(&shelf, None, Tracker::Unknown).title, "No match in On hold");
        assert_eq!(search_whole_list(&shelf), Shelf { text: "x".into(), ..whole_list() });
        shelf.text.clear();
        assert_eq!(empty(&shelf, None, Tracker::Unknown).steps, [Step::Browse]);
    }

    #[test]
    fn numbers_read_like_today() {
        assert_eq!(
            (grouped(1_234_567), grouped(-1_000), grouped(999)),
            ("1,234,567".into(), "-1,000".into(), "999".into())
        );
        assert_eq!((tenths(0.25), tenths(1.45), tenths(7.75)), ("0.3".into(), "1.4".into(), "7.8".into()));
        assert_eq!(episode_span(&[1, 2, 3, 5]), "Episodes 1–3, 5");
        assert_eq!(episode_span(&[1, 3, 5, 7, 9]), "5 episodes");
    }
}
