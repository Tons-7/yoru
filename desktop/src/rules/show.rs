use jiff::Span;
use jiff::civil::Date;

use super::episodes::{in_hand, not_out_numbers, not_out_yet, passed_over};
use super::home::{aired_by, plain_text};
use super::library::{
    aired_of, clock_time, episode_count, format_name, grouped, part_name, person_name, play_label, score_text,
    score_word, status_label, tenths, time_left,
};
use super::schedule::{Clock, StartDate};
use crate::server::browse::Card;
use crate::server::episodes::Episode;
use crate::server::library::Shelved;
use crate::server::settings::{Account, Prefs};
use crate::server::shows::{
    Airing, Character, Credit, Delay, Extra, Facts, Follow, ListStatus, Page, Resume, Season, SeasonPlace, Synced,
    Theme, Voice,
};

pub const REWATCH_HINT: &str = "Marks the show as rewatching, which counts progress from the start again";
pub const REWATCH_NOTE: &str = "Progress and ticks reset";
pub const CAUGHT_UP: &str = "You are caught up. The next episode has not aired yet.";
pub const CAST_SHOWN: usize = 24;
pub const CAST_MOST: usize = 120;
pub const THEMES_SHOWN: usize = 4;
pub const ROLES_SHOWN: usize = 5;

const DAY_MILLIS: i64 = 86_400_000;
const WEEK: i64 = 7 * 86_400;
const LEAST_NEW: usize = 6;

fn known(number: Option<i64>) -> Option<i64> {
    number.filter(|number| *number != 0)
}

fn said(text: &str) -> Option<&str> {
    Some(text).filter(|text| !text.is_empty())
}

fn joined(parts: impl IntoIterator<Item = Option<String>>) -> String {
    let parts = parts.into_iter().flatten().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(" · ")
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(|letter| letter.to_uppercase().to_string());
    first.unwrap_or_default() + &letters.as_str().to_lowercase()
}

fn eps(count: i64) -> String {
    format!("{count} {}", if count == 1 { "ep" } else { "eps" })
}

fn ahead(clock: &Clock, unix: i64) -> i64 {
    unix.saturating_mul(1000).saturating_sub(clock.now_millis)
}

fn whole_date(date: Date) -> String {
    date.strftime("%b %-d, %Y").to_string()
}

fn date_words(year: i64, month: i64, day: i64) -> Option<String> {
    if year == 0 {
        return None;
    }
    if month == 0 {
        return Some(year.to_string());
    }
    let first = Date::new(i16::try_from(year).ok()?, i8::try_from(month).ok()?, 1).ok()?;
    let date = first.checked_add(Span::new().try_days(day.max(1) - 1).ok()?).ok()?;
    Some(if day == 0 { date.strftime("%b %Y").to_string() } else { whole_date(date) })
}

#[derive(Clone, Debug, PartialEq)]
pub enum Lead {
    Play { episode: i64, label: String, done: Option<f64> },
    Rewatch { label: &'static str, yes: &'static str },
    Wait { label: String, note: &'static str },
}

#[derive(Clone, Copy, Debug)]
pub struct Watching<'a> {
    pub page: &'a Page,
    pub episodes: &'a [Episode],
    pub skips_filler: Option<bool>,
}

impl<'a> Watching<'a> {
    fn following(&self) -> Option<&'a Episode> {
        self.episodes.iter().find(|episode| episode.number > self.page.progress)
    }

    fn next(&self) -> Option<&'a Episode> {
        let kept = |episode: &&Episode| episode.number > self.page.progress && !passed_over(episode);
        let skips = self.skips_filler == Some(true);
        skips.then(|| self.episodes.iter().find(kept)).flatten().or_else(|| self.following())
    }

    fn film(&self) -> bool {
        is_film(&self.page.facts) && self.episodes.len() <= 1
    }

    pub fn known_total(&self) -> i64 {
        known(self.page.episode_count).or(self.page.facts.episodes).unwrap_or(0)
    }

    pub fn needs_settings(&self) -> bool {
        self.skips_filler.is_none() && self.page.resume.is_none() && self.following().is_some_and(passed_over)
    }

    pub fn first(&self) -> i64 {
        let resumed = self.page.resume.as_ref().and_then(|resume| resume.episode);
        let after = self.page.progress + 1;
        let guess = || if self.episodes.is_empty() { after } else { after.min(self.episodes.len() as i64) };
        resumed.or_else(|| self.next().map(|next| next.number)).unwrap_or_else(|| known(Some(guess())).unwrap_or(1))
    }

    pub fn finished(&self) -> bool {
        let (page, progress) = (self.page, self.page.progress);
        let open = matches!(page.facts.status.as_str(), "RELEASING" | "HIATUS");
        let listed = if open { 0 } else { self.episodes.len() as i64 };
        let total = known(Some(self.known_total())).unwrap_or(listed);
        let through = progress > 0 && total > 0 && progress >= total && self.next().is_none();
        page.resume.is_none() && (page.list_status == Some(ListStatus::Completed) || through)
    }

    pub fn lead(&self, clock: &Clock) -> Lead {
        let (page, film) = (self.page, self.film());
        let status = page.facts.status.as_str();
        let (first, next) = (self.first(), self.next());
        let shown = self.episodes.iter().find(|episode| episode.number == first).map_or(first, |own| own.display);
        if let Some(resume) = &page.resume {
            let name = if film { "Resume".into() } else { format!("Resume Ep {shown}") };
            let length = resume.duration.filter(|length| *length > 0.);
            let done = length.map(|length| (resume.position / length).min(1.));
            return Lead::Play { episode: first, label: resume_label(&name, resume), done };
        }
        if self.finished() {
            return match film {
                true => Lead::Rewatch { label: "Watch again", yes: "Start again" },
                false => Lead::Rewatch { label: "Rewatch from Ep 1", yes: "Restart from Ep 1" },
            };
        }
        let note = if page.progress > 0 { CAUGHT_UP } else { "" };
        let wait = |label: String| Lead::Wait { label, note };
        let coming = next.filter(|next| !in_hand(next) && next.air_date.is_some_and(|at| ahead(clock, at) > 0));
        if let Some(at) = coming.and_then(|next| next.air_date) {
            let what = if film { "Out".into() } else { format!("Ep {shown} out") };
            return wait(format!("{what} {}", clock.when(at).replace("Tomorrow", "tomorrow")));
        }
        let unreleased = status == "NOT_YET_RELEASED";
        let premiered = page.facts.next.as_ref().is_some_and(|next| next.episode > 1);
        let absent = next.is_none_or(|next| not_out_yet(next, clock.now_millis, unreleased));
        if page.progress == 0 && unreleased && !premiered && absent {
            return wait("Not out yet".into());
        }
        let open = matches!(status, "RELEASING" | "HIATUS");
        if next.is_none() && page.progress > 0 && !self.episodes.is_empty() && open {
            return wait(format!("No date for Ep {} yet", page.progress + 1));
        }
        let label = if film { "Play".into() } else { format!("Play Ep {shown}") };
        Lead::Play { episode: first, label, done: None }
    }
}

pub fn is_film(facts: &Facts) -> bool {
    facts.format.eq_ignore_ascii_case("MOVIE")
}

fn resume_label(name: &str, resume: &Resume) -> String {
    let left = resume.duration.is_some_and(|length| length > 0. && length > resume.position);
    let words = if left { time_left(resume.position, resume.duration) } else { clock_time(resume.position) };
    format!("{name} · {words}")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NextSeason<'a> {
    pub season: &'a Season,
    pub episode: i64,
    pub needs_episodes: bool,
}

impl<'a> NextSeason<'a> {
    pub fn after(id: i64, seasons: &'a [Season]) -> Option<Self> {
        let at = seasons.iter().find(|season| season.id == id)?.ordinal;
        let status = |season: &Season| season.status.clone().unwrap_or_default();
        let later = seasons.iter().filter(|season| {
            season.ordinal > at && status(season) != "CANCELLED" && season.list_status != Some(ListStatus::Dropped)
        });
        let season = later.min_by_key(|season| season.ordinal)?;
        let running = matches!(status(season).as_str(), "RELEASING" | "FINISHED");
        if !running || season.list_status == Some(ListStatus::Completed) || is_through(season) {
            return None;
        }
        let needs_episodes = season.progress > 0 && status(season) != "FINISHED";
        Some(Self { season, episode: season.progress + 1, needs_episodes })
    }

    pub fn plays(&self, episodes: &[Episode], now: i64) -> bool {
        let out = |episode: &Episode| episode.number == self.episode;
        !self.needs_episodes || (episodes.iter().any(out) && !not_out_numbers(episodes, now).contains(&self.episode))
    }

    pub fn label(&self) -> String {
        let part = part_name(self.season.format.as_deref());
        let from = if self.episode > 1 { format!(" · Ep {}", self.episode) } else { String::new() };
        format!("Play next {part}{from}")
    }
}

fn is_through(season: &Season) -> bool {
    known(season.episodes).is_some_and(|count| season.progress >= count)
}

fn name_of(season: &Season) -> &str {
    let english = season.english.as_deref().unwrap_or_default();
    [season.title.as_str(), english, &season.romaji].into_iter().find(|name| !name.is_empty()).unwrap_or_default()
}

pub fn other_titles(facts: &Facts, title: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in [&facts.native, &facts.romaji, &facts.english] {
        if !name.is_empty() && name != title && !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fact {
    Score,
    Format,
    Season,
    Episodes,
    Length,
    Rewatched,
    Status,
    Delay,
}

pub fn airing_word(status: &str) -> Option<&'static str> {
    Some(match status {
        "RELEASING" => "Airing",
        "FINISHED" => "Finished",
        "NOT_YET_RELEASED" => "Upcoming",
        "HIATUS" => "On hiatus",
        "CANCELLED" => "Cancelled",
        _ => return None,
    })
}

fn season_words(facts: &Facts) -> Option<String> {
    let year = known(facts.year)?;
    Some(if facts.season.is_empty() { year.to_string() } else { format!("{} {year}", capital(&facts.season)) })
}

fn out_words(facts: &Facts, episodes: &[Episode], clock: &Clock) -> Option<String> {
    let airing = facts.status == "RELEASING";
    let dated = episodes.iter().filter(|episode| {
        let at = known(episode.air_date);
        airing && at.is_some_and(|at| ahead(clock, at) <= 0 || in_hand(episode))
    });
    let aired = match &facts.next {
        Some(next) => Some(next.episode - 1),
        None => dated.map(|episode| episode.number).max(),
    };
    match (known(aired), known(facts.episodes)) {
        (Some(aired), Some(total)) if airing && aired < total => Some(format!("{aired} of {total} out")),
        (_, Some(total)) => Some(eps(total)),
        (Some(aired), None) => Some(format!("{aired} out")),
        (None, None) => None,
    }
}

fn next_words(next: &Airing, clock: &Clock) -> String {
    let at = next.airing_at;
    let when = match ahead(clock, at) < DAY_MILLIS {
        true => clock.relative(at),
        false => clock.date(at).strftime("%a, %b %-d").to_string(),
    };
    format!(" · Ep {} {when}", next.episode)
}

pub fn facts_line(page: &Page, episodes: &[Episode], clock: &Clock) -> Vec<(Fact, String)> {
    let facts = &page.facts;
    let film = is_film(facts);
    let next = facts.next.as_ref().filter(|next| ahead(clock, next.airing_at) > 0);
    let status = airing_word(&facts.status);
    let parts = [
        (Fact::Score, known(facts.score).map(|score| format!("★ {}", tenths(score as f64 / 10.)))),
        (Fact::Format, said(&facts.format).map(|format| format_name(Some(format)))),
        (Fact::Season, season_words(facts)),
        (Fact::Episodes, if film { None } else { out_words(facts, episodes, clock) }),
        (Fact::Length, known(facts.minutes).filter(|_| film).map(|minutes| format!("{minutes} min"))),
        (Fact::Rewatched, known(Some(page.repeat)).map(|times| format!("Rewatched ×{times}"))),
        (Fact::Status, status.map(|word| word.to_string() + &next.map_or_else(String::new, |n| next_words(n, clock)))),
        (Fact::Delay, page.delay.as_ref().map(delay_words)),
    ];
    parts.into_iter().filter_map(|(fact, text)| Some((fact, text?))).collect()
}

fn delay_words(delay: &Delay) -> String {
    let date = if delay.now_at == 0 { " · no new date yet" } else { "" };
    format!("Ep {} delayed{date}", delay.episode)
}

pub fn delay_hint(delay: &Delay, clock: &Clock) -> String {
    let at = delay.was_at;
    let time = clock.time(at);
    let (time, half) = time.split_at(time.find(' ').unwrap_or(time.len()));
    format!("Was due {}, {time}:{:02}{half}", clock.date(at).strftime("%-m/%-d/%Y"), at.rem_euclid(60))
}

fn start_words(facts: &Facts, clock: &Clock) -> Option<String> {
    if let Some(next) = facts.next.as_ref().filter(|next| next.episode == 1) {
        return Some(whole_date(clock.date(next.airing_at)));
    }
    fuzzy(&facts.start)
}

fn fuzzy(date: &crate::server::shows::Date) -> Option<String> {
    date_words(date.year?, date.month.unwrap_or(0), date.day.unwrap_or(0))
}

fn aired_words(facts: &Facts, clock: &Clock) -> Option<String> {
    let start = start_words(facts, clock)?;
    Some(match (facts.status.as_str(), fuzzy(&facts.end)) {
        ("RELEASING", _) => format!("{start} to now"),
        ("NOT_YET_RELEASED", _) => format!("Starts {start}"),
        (_, Some(end)) if end != start => format!("{start} to {end}"),
        _ => start,
    })
}

fn source_name(source: &str) -> Option<String> {
    let name = source.replace('_', " ").to_lowercase();
    (!matches!(name.as_str(), "" | "other" | "unknown")).then(|| capital(&name))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum About {
    Text(String),
    Studios,
}

pub fn about_line(facts: &Facts, clock: &Clock) -> Vec<About> {
    let source = source_name(&facts.origin).map(|name| match name.as_str() {
        "Original" => "Original story".into(),
        "Anime" => "From another anime".into(),
        _ => format!("From the {}", name.to_lowercase()),
    });
    let length = known(facts.minutes).filter(|_| !is_film(facts)).map(|minutes| format!("{minutes} min episodes"));
    let studios = (!facts.studios.is_empty()).then_some(About::Studios);
    let text = |words: Option<String>| words.map(About::Text);
    [text(source), studios, text(aired_words(facts, clock)), text(length)].into_iter().flatten().collect()
}

pub fn about_rows(facts: &Facts, clock: &Clock) -> Vec<(&'static str, About)> {
    let upcoming = facts.status == "NOT_YET_RELEASED";
    let aired = if upcoming { start_words(facts, clock) } else { aired_words(facts, clock) };
    let each = if is_film(facts) { "" } else { " per episode" };
    let text = |words: Option<String>| words.map(About::Text);
    let rows = [
        (if upcoming { "Starts" } else { "Aired" }, text(aired)),
        (if facts.studios.len() > 1 { "Studios" } else { "Studio" }, Some(About::Studios)),
        ("Source", text(source_name(&facts.origin))),
        ("Season", text(season_words(facts))),
        ("Length", text(known(facts.minutes).map(|minutes| format!("{minutes} min{each}")))),
    ];
    let told = |about: &About| *about != About::Studios || !facts.studios.is_empty();
    rows.into_iter().filter_map(|(label, about)| Some((label, about.filter(told)?))).collect()
}

const NAMED: [(&str, &str); 28] = [
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{a0}"),
    ("hellip", "…"),
    ("mdash", "\u{2014}"),
    ("ndash", "–"),
    ("lsquo", "‘"),
    ("rsquo", "’"),
    ("ldquo", "“"),
    ("rdquo", "”"),
    ("laquo", "«"),
    ("raquo", "»"),
    ("bull", "•"),
    ("middot", "·"),
    ("times", "×"),
    ("deg", "°"),
    ("copy", "©"),
    ("reg", "®"),
    ("trade", "™"),
    ("eacute", "é"),
    ("egrave", "è"),
    ("aacute", "á"),
    ("ouml", "ö"),
    ("uuml", "ü"),
    ("ntilde", "ñ"),
];

fn entity(name: &str) -> Option<String> {
    let Some(number) = name.strip_prefix('#') else {
        return NAMED.iter().find(|(known, _)| *known == name).map(|(_, text)| text.to_string());
    };
    let code = match number.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => number.parse().ok()?,
    };
    char::from_u32(code).filter(|letter| *letter != '\0').map(String::from)
}

pub fn decoded(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        match after.split_once(';').and_then(|(name, tail)| Some((entity(name)?, tail))) {
            Some((letter, tail)) => {
                out.push_str(&letter);
                rest = tail;
            }
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn synopsis(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(at) = rest.find(['<', '&']) {
        text.push_str(&rest[..at]);
        rest = &rest[at..];
        let after = &rest[1..];
        let opens = after.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'));
        if rest.starts_with('<') && opens {
            let end = if after.starts_with("!--") {
                rest.find("-->").map(|at| at + 3)
            } else {
                rest.find('>').map(|at| at + 1)
            };
            rest = end.map_or("", |end| &rest[end..]);
        } else if let Some((name, tail)) = after.split_once(';').filter(|_| rest.starts_with('&'))
            && let Some(letter) = entity(name)
        {
            text.push_str(&letter);
            rest = tail;
        } else {
            text.push_str(&rest[..1]);
            rest = after;
        }
    }
    text.push_str(rest);
    text.trim_start().to_string()
}

fn youtube(link: &str) -> Option<&str> {
    let starts = ["youtu.be/", "?v=", "&v=", "/embed/"];
    let ids = link.char_indices().filter_map(|(at, _)| {
        let id = starts.iter().find_map(|start| link[at..].strip_prefix(start))?;
        let end = id.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(id.len());
        (end >= 6).then(|| &id[..end])
    });
    ids.into_iter().next()
}

pub fn trailers<'a>(facts: &'a Facts, extra: Option<&'a Extra>) -> Vec<&'a str> {
    let mut ids: Vec<&str> = youtube(&facts.trailer).into_iter().collect();
    let other = extra.and_then(|extra| youtube(&extra.trailer));
    ids.extend(other.filter(|other| !ids.contains(other)));
    ids
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tile {
    pub name: String,
    pub line: String,
    pub state: String,
    pub done: bool,
}

impl Tile {
    pub fn of(season: &Season) -> Self {
        let through = is_through(season);
        let listed = status_label(season.list_status);
        let state = match season.progress {
            _ if !listed.is_empty() => listed.into(),
            1.. if through => "Watched".into(),
            seen @ 1.. => format!("{seen} watched"),
            _ => String::new(),
        };
        let year = season.year.map_or("TBA".into(), |year| year.to_string());
        let name = said(name_of(season)).map_or_else(|| format!("Anime {}", season.id), String::from);
        let film = season.format.as_deref() == Some("MOVIE") && season.episodes == Some(1);
        Self {
            name,
            line: joined([Some(year), known(season.episodes).filter(|_| !film).map(eps)]),
            state,
            done: season.list_status == Some(ListStatus::Completed) || (listed.is_empty() && through),
        }
    }
}

const KINDS: [&str; 10] =
    ["Film", "Special", "OVA", "ONA", "Side story", "Main story", "Spin-off", "Alternative", "Recap", "Related"];

fn kind_of(season: &Season) -> usize {
    let name = match (season.format.as_deref(), season.kind.as_str()) {
        (Some("MOVIE"), _) => "Film",
        (_, "SUMMARY") => "Recap",
        (Some("SPECIAL"), _) => "Special",
        (Some("OVA"), _) => "OVA",
        (Some("ONA"), _) => "ONA",
        (_, "SIDE_STORY") => "Side story",
        (_, "PARENT") => "Main story",
        (_, "SPIN_OFF") => "Spin-off",
        (_, "ALTERNATIVE") => "Alternative",
        _ => "Related",
    };
    KINDS.iter().position(|kind| *kind == name).unwrap_or(KINDS.len() - 1)
}

fn several(kind: &str, count: usize) -> String {
    match kind.strip_suffix("story") {
        _ if count < 2 || kind == "Related" => kind.into(),
        Some(start) => format!("{start}stories"),
        None => format!("{kind}s"),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Related<'a> {
    all: Vec<(&'static str, &'a Season)>,
    kinds: Vec<(&'static str, usize)>,
}

impl<'a> Related<'a> {
    pub fn of(entries: &'a [Season]) -> Option<Self> {
        let mut sorted: Vec<_> = entries.iter().map(|entry| (kind_of(entry), entry)).collect();
        sorted.sort_by_key(|(rank, _)| *rank);
        let all: Vec<_> = sorted.into_iter().map(|(rank, entry)| (KINDS[rank], entry)).collect();
        let same = |run: &[(&'static str, &Season)]| Some((run.first()?.0, run.len()));
        let kinds: Vec<_> = all.chunk_by(|a, b| a.0 == b.0).filter_map(same).collect();
        (!all.is_empty()).then_some(Self { all, kinds })
    }

    fn mixed(&self) -> bool {
        self.kinds.len() > 1
    }

    pub fn title(&self) -> String {
        match self.kinds[..] {
            [(kind, count)] if count > 1 => format!("{} · {count}", several(kind, count)),
            [(kind, _)] => kind.into(),
            _ => "Related".into(),
        }
    }

    pub fn pills(&self) -> Vec<(Option<&'static str>, String, usize)> {
        if !self.mixed() {
            return Vec::new();
        }
        let every = (None, String::from("All"), self.all.len());
        let each = self.kinds.iter().map(|(kind, count)| (Some(*kind), several(kind, *count), *count));
        std::iter::once(every).chain(each).collect()
    }

    pub fn shown(&self, only: Option<&str>) -> Vec<(Option<&'static str>, &'a Season)> {
        let only = only.filter(|only| self.kinds.iter().any(|(kind, _)| kind == only));
        let kept = self.all.iter().filter(|(kind, _)| only.is_none_or(|only| *kind == only));
        kept.map(|(kind, entry)| (self.mixed().then_some(*kind), *entry)).collect()
    }
}

pub fn list_label(status: Option<ListStatus>) -> &'static str {
    match status_label(status) {
        "" => "Add to list",
        label => label,
    }
}

pub fn list_spoken(status: Option<ListStatus>, title: &str) -> String {
    let listed = if status_label(status).is_empty() { "" } else { "Listed as " };
    let title = if title.is_empty() { String::new() } else { format!(": {title}") };
    format!("{listed}{}{title}", list_label(status))
}

pub fn asks_to_rewatch(from: Option<ListStatus>, to: ListStatus) -> bool {
    to == ListStatus::Repeating && from != Some(ListStatus::Repeating)
}

fn connected(accounts: &[Account]) -> Vec<&str> {
    accounts.iter().filter(|account| account.connected).map(|account| account.name.as_str()).collect()
}

pub fn remove_note(accounts: &[Account]) -> Option<String> {
    let names = connected(accounts);
    (!names.is_empty()).then(|| format!("Also removes it from {}", names.join(" and ")))
}

pub fn score_button(score: i64) -> String {
    if score > 0 { format!("{}/10", score_text(score)) } else { "Rate".into() }
}

pub fn score_spoken(score: i64) -> String {
    if score > 0 { format!("{} out of 10, {}", score_text(score), score_word(score)) } else { "Not rated".into() }
}

pub fn score_at(part: f64) -> i64 {
    ((part * 20.).ceil() as i64).clamp(1, 20) * 5
}

pub fn score_key(score: i64, key: &str) -> Option<i64> {
    let by = |step: i64| Some((score + step).clamp(0, 100));
    match key {
        "right" | "up" => by(5),
        "left" | "down" => by(-5),
        "pageup" => by(10),
        "pagedown" => by(-10),
        "home" => Some(0),
        "end" => Some(100),
        _ => None,
    }
}

pub fn score_note(score: i64, saved: bool, accounts: &[Account]) -> String {
    let rounds = |account: &&Account| {
        score % 10 != 0 && account.connected && !account.reconnect && account.score_format == "POINT_10"
    };
    let names: Vec<&str> = accounts.iter().filter(rounds).map(|account| account.name.as_str()).collect();
    let rounded = (!names.is_empty()).then(|| format!("{} on {}", (score + 5).div_euclid(10), names.join(" and ")));
    joined([saved.then(|| "Saved".into()), rounded])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Send {
    Watched(i64),
    NotWatchedFrom(i64),
}

pub fn progress_to_send(from: i64, to: i64) -> Option<Send> {
    match to.cmp(&from) {
        std::cmp::Ordering::Greater => Some(Send::Watched(to)),
        std::cmp::Ordering::Less => Some(Send::NotWatchedFrom(to + 1)),
        std::cmp::Ordering::Equal => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    start: i64,
    total: Option<i64>,
    aired: Option<i64>,
    most: Option<i64>,
}

impl Edit {
    pub fn of(item: &Shelved, now: i64) -> Self {
        let total = known(item.episodes);
        let aired = aired_of(item.episodes, item.next_episode, item.next_airing_at, item.airing.as_deref(), now);
        let start = item.progress;
        let most = match aired {
            None => total,
            Some(aired) => Some(aired.min(total.unwrap_or(aired)).max(start)),
        };
        Self { start, total, aired, most }
    }

    pub fn fit(&self, count: i64) -> i64 {
        count.min(self.most.unwrap_or(i64::MAX)).max(0)
    }

    pub fn typed(text: &str) -> String {
        text.chars().filter(char::is_ascii_digit).take(5).collect()
    }

    pub fn can_type(&self) -> bool {
        self.most != Some(0)
    }

    pub fn can_add(&self, count: i64) -> bool {
        self.most.is_none_or(|most| count < most)
    }

    pub fn under(&self) -> String {
        let aired = || self.aired.map(|aired| format!("{} out so far", grouped(aired)));
        self.total.map(|total| format!("{} in total", grouped(total))).or_else(aired).unwrap_or_default()
    }

    pub fn note(&self, status: Option<ListStatus>, count: i64) -> String {
        let last = self.total.is_some_and(|total| count >= total);
        match self.most {
            _ if last && count > self.start && status != Some(ListStatus::Completed) => {
                "The last episode: this marks it Completed.".into()
            }
            Some(most) if !last && count >= most => format!("Episode {} isn't out yet.", count + 1),
            _ => String::new(),
        }
    }

    pub fn remove_label(status: Option<ListStatus>) -> &'static str {
        if status.is_some() { "Remove from list" } else { "Remove from favourites" }
    }
}

const DOWNLOADS: &str = "autodownload.enabled";
const WAIT: &str = "autodownload.wait_hours";
const WAITS: [(&str, &str); 5] = [
    ("0", "Don't wait"),
    ("1", "Up to 1 hour"),
    ("3", "Up to 3 hours"),
    ("6", "Up to 6 hours"),
    ("12", "Up to 12 hours"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupList {
    Prefer,
    Avoid,
    Exclude,
}

impl GroupList {
    pub const ALL: [Self; 3] = [Self::Prefer, Self::Avoid, Self::Exclude];

    pub fn key(self) -> &'static str {
        match self {
            Self::Prefer => "release.prefer_groups",
            Self::Avoid => "release.avoid_groups",
            Self::Exclude => "release.exclude_terms",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Prefer => "Prefer groups",
            Self::Avoid => "Avoid groups",
            Self::Exclude => "Exclude words",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Self::Prefer => "Prefer",
            Self::Avoid => "Avoid",
            Self::Exclude => "Exclude",
        }
    }

    pub fn example(self, general: &[String]) -> String {
        match self {
            _ if !general.is_empty() => general.join(", "),
            Self::Prefer => "SubsPlease".into(),
            Self::Avoid => "A group".into(),
            Self::Exclude => "x265 mini".into(),
        }
    }
}

pub fn words_in(saved: Option<&String>) -> Vec<String> {
    saved.and_then(|saved| serde_json::from_str(saved).ok()).unwrap_or_default()
}

pub fn words_to_save(typed: &str, own: &[String]) -> Option<String> {
    let words: Vec<&str> = typed.split(',').map(str::trim).filter(|word| !word.is_empty()).collect();
    if words.join(",") == own.join(",") {
        return None;
    }
    Some(if words.is_empty() { String::new() } else { serde_json::to_string(&words).unwrap_or_default() })
}

pub fn note_to_save<'a>(typed: &'a str, saved: &str) -> Option<&'a str> {
    let nothing = typed.trim().is_empty() && saved.is_empty();
    (typed != saved && !nothing).then_some(typed)
}

#[derive(Clone, Copy, Debug)]
pub struct ThisShow<'a> {
    pub follow: &'a Follow,
    pub status: Option<ListStatus>,
    pub prefs: Option<&'a Prefs>,
    pub alerts_off: bool,
}

impl ThisShow<'_> {
    pub fn never_downloads(&self) -> bool {
        !self.follow.tracked && matches!(self.status, Some(ListStatus::Completed | ListStatus::Dropped))
    }

    pub fn downloads(&self) -> bool {
        let Some(prefs) = self.prefs else { return false };
        let on =
            |values: &std::collections::BTreeMap<String, String>| values.get(DOWNLOADS).is_some_and(|v| v == "true");
        on(&prefs.effective) && !self.never_downloads() && (self.follow.tracked || on(&prefs.overrides))
    }

    pub fn alert_words(&self) -> String {
        let marked = || super::alerts::why_no_alerts("This show", self.follow);
        match self.follow.because.as_str() {
            _ if self.alerts_off => "Off for every show in Settings".into(),
            _ if !self.follow.on => marked().unwrap_or_else(|| "Off".into()),
            "watching" => "On because it's on Watching".into(),
            "auto" => "On with auto-download".into(),
            _ => "On".into(),
        }
    }

    pub fn download_words(&self) -> String {
        if self.never_downloads() {
            return format!("This show is marked {}, so nothing is downloaded.", status_label(self.status));
        }
        "Each one is queued as soon as it's out.".into()
    }

    pub fn wanted_words(&self) -> Option<String> {
        known(Some(self.follow.wanted)).map(|episode| format!("Episode {episode} downloads when it's out"))
    }

    pub fn summary(&self) -> String {
        let alerts = match self.follow.on {
            _ if self.alerts_off => "Alerts off in Settings",
            true => "Alerts on",
            false => "Alerts off",
        };
        let downloads = if self.downloads() { "Auto-download on" } else { "Auto-download off" };
        let wanted = known(Some(self.follow.wanted)).map(|episode| format!("Ep {episode} downloads when out"));
        joined([Some(alerts.into()), self.prefs.map(|_| downloads.into()), wanted])
    }

    pub fn group_words(&self) -> String {
        let own = |list: GroupList| {
            let words = words_in(self.prefs.and_then(|prefs| prefs.overrides.get(list.key())));
            (!words.is_empty()).then(|| format!("{} {}", list.short(), words.join(", ")))
        };
        match joined(GroupList::ALL.map(own)) {
            words if words.is_empty() => "Your choices from Settings".into(),
            words => words,
        }
    }

    pub fn wait(&self) -> String {
        self.prefs.and_then(|prefs| prefs.overrides.get(WAIT)).cloned().unwrap_or_default()
    }
}

pub fn waits(general: Option<&Prefs>) -> Vec<(&'static str, String)> {
    let hours = general.and_then(|prefs| prefs.effective.get(WAIT)).map_or("0", String::as_str);
    let words = match hours {
        "0" => "don't wait".into(),
        "1" => "1 hour".into(),
        "" => "0 hours".into(),
        hours => format!("{hours} hours"),
    };
    let own = WAITS.map(|(value, label)| (value, label.to_string()));
    std::iter::once(("", format!("Default ({words})"))).chain(own).collect()
}

pub fn has_filler(episodes: &[Episode]) -> bool {
    episodes.iter().any(passed_over)
}

pub fn sync_line(sync: &Synced, accounts: &[Account]) -> String {
    let names = connected(accounts);
    let kept = |name: &&str| if *name == "AniList" { sync.anilist } else { sync.mal };
    let targets: Vec<&str> = names.iter().copied().filter(kept).collect();
    let only = if targets.len() < names.len() { " only" } else { "" };
    match (names.is_empty(), targets.is_empty()) {
        (true, _) => "No account connected, so progress stays in Yoru.".into(),
        (_, true) => format!("Not on {}, so progress stays in Yoru.", names.join(" or ")),
        _ => format!("Syncs to {}{only}.", targets.join(" and ")),
    }
}

pub fn voice_of(character: &Character, dubbed: bool) -> Option<&Voice> {
    let english = character.voices.iter().find(|voice| dubbed && voice.language == "English");
    english.or_else(|| character.voices.first())
}

pub fn voice_words(voice: &Voice, dubbed: bool) -> String {
    let name = person_name(&voice.name);
    if dubbed && voice.language != "English" { format!("{name} · {}", voice.language) } else { name }
}

pub fn cast_button(count: usize, open: bool) -> Option<String> {
    (count > CAST_SHOWN).then(|| match count {
        _ if open => "Show fewer".into(),
        count if count > CAST_MOST => format!("Show {CAST_MOST} of {count}"),
        _ => format!("Show all {count}"),
    })
}

pub fn credits_title(extra: &Extra) -> Option<&'static str> {
    let music = !extra.openings.is_empty() || !extra.endings.is_empty();
    match (music, !extra.staff.is_empty()) {
        (true, true) => Some("Music & staff"),
        (true, false) => Some("Music"),
        (false, true) => Some("Staff"),
        (false, false) => None,
    }
}

pub fn themes<'a>(label: &str, themes: &'a [Theme], open: bool) -> Vec<(String, &'a Theme)> {
    let skipped = if open { 0 } else { themes.len().saturating_sub(THEMES_SHOWN) };
    let named = |at: usize| if themes.len() > 1 { format!("{label} {}", at + 1) } else { label.to_string() };
    themes.iter().enumerate().skip(skipped).map(|(at, theme)| (named(at), theme)).collect()
}

pub fn theme_episodes(told: &str) -> String {
    let text = told.trim();
    let number = |word: &str| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    match text.split_once('-').map(|(from, to)| (from.trim_end(), to.trim_start())) {
        None if number(text) => format!("Ep {text}"),
        Some((from, "")) if number(from) => format!("from Ep {from}"),
        Some((from, to)) if number(from) && number(to) => format!("Eps {from} to {to}"),
        _ if text.starts_with(|first: char| first.is_ascii_digit()) => format!("Eps {text}"),
        _ => text.to_string(),
    }
}

pub fn staff(staff: &[Credit]) -> Vec<(String, Vec<&Credit>)> {
    let mut roles: Vec<(&str, Vec<&Credit>)> = Vec::new();
    for credit in staff {
        match roles.iter_mut().find(|(role, _)| *role == credit.role) {
            Some((_, people)) => people.push(credit),
            None => roles.push((&credit.role, vec![credit])),
        }
    }
    roles.into_iter().map(|(role, people)| (role_name(role, people.len()), people)).collect()
}

fn role_name(role: &str, people: usize) -> String {
    let name = capital(role);
    let plural = people > 1 && (name.ends_with("or") || name.ends_with("er"));
    if plural { name + "s" } else { name }
}

pub fn new_to_you(cards: &[Card]) -> Vec<&Card> {
    let mut fresh: Vec<&Card> = cards.iter().filter(|card| !card.on_list).collect();
    if fresh.len() < LEAST_NEW {
        let over = |card: &&Card| matches!(card.list_status, Some(ListStatus::Completed | ListStatus::Dropped));
        fresh.extend(cards.iter().filter(|card| card.on_list && !over(card)));
    }
    fresh
}

pub fn alike_title(source: &str) -> &'static str {
    if source == "genre" { "Similar genres" } else { "More like this" }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Poster {
    pub badge: Option<String>,
    pub line: String,
    pub score: Option<String>,
    pub next: Option<i64>,
    pub plays: bool,
}

impl Poster {
    pub fn of(card: &Card, clock: &Clock) -> Self {
        let status = card.status.as_deref().unwrap_or_default();
        let total = known(card.episodes);
        let aired = aired_by(card, clock.now());
        let released = aired.or(card.episodes);
        let over = match released {
            Some(released) => card.progress >= released,
            None => status == "FINISHED",
        };
        let next = (status != "NOT_YET_RELEASED" && !over).then_some(card.progress + 1);
        let current = matches!(card.list_status, Some(ListStatus::Current | ListStatus::Repeating));
        let near = card.next_airing_at != 0 && ahead(clock, card.next_airing_at).saturating_abs() <= WEEK * 1000;
        let aired = known(aired);
        let badge = aired.filter(|_| status == "RELEASING" && near).map(|n| format!("New Ep {n}"));
        let line = match status {
            "NOT_YET_RELEASED" => start_line(card, clock).unwrap_or_else(|| "Date not set yet".into()),
            "RELEASING" => match (aired, total) {
                (Some(aired), Some(total)) if total > aired => format!("Airing · {aired}/{total}"),
                (Some(aired), _) => format!("Ep {aired} out"),
                _ => "Airing".into(),
            },
            _ => {
                let count = total.map(|n| format!("{} {}", grouped(n), if n == 1 { "ep" } else { "eps" }));
                joined([Some(format_name(card.format.as_deref())), count])
            }
        };
        let score = known(card.score).map(|score| tenths(score as f64 / 10.));
        Self { badge, line, score, next, plays: next.is_some() && card.progress > 0 && current }
    }
}

fn start_line(card: &Card, clock: &Clock) -> Option<String> {
    if card.next_episode == 1 && card.next_airing_at != 0 {
        return clock.starts(&clock.date(card.next_airing_at).strftime("%Y-%m-%d").to_string());
    }
    clock.starts(&card.start_date)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hover {
    pub format: String,
    pub seasons: String,
    pub status: Option<&'static str>,
    pub other_title: String,
    pub score: Option<String>,
    pub episodes: Option<String>,
    pub length: Option<String>,
    pub coming: Option<String>,
    pub synopsis: String,
    pub rows: Vec<(&'static str, String)>,
    pub watched: Option<(String, f64)>,
    pub play: Option<(i64, String)>,
}

impl Hover {
    pub fn of(card: &Card, place: Option<&SeasonPlace>, started: bool, clock: &Clock) -> Self {
        let status = card.status.as_deref();
        let aired = aired_by(card, clock.now());
        let english = card.english.as_deref().unwrap_or_default();
        let romaji = Some(card.romaji.as_str()).filter(|name| !name.is_empty() && *name != card.title);
        let seasons = place.map_or_else(String::new, |place| match place.total {
            0 => String::new(),
            1 if status == Some("NOT_YET_RELEASED") => String::new(),
            1 => "1 season".into(),
            total => format!("Season {} of {total}", place.season),
        });
        let coming = card.next_episode != 0 && card.next_airing_at != 0 && ahead(clock, card.next_airing_at) > 0;
        let studios: Vec<&str> = card.studios.iter().map(|studio| studio.name.as_str()).collect();
        let genres: Vec<&str> = card.genres.iter().take(4).map(String::as_str).collect();
        let rows = [
            (if status == Some("NOT_YET_RELEASED") { "Starts" } else { "Aired" }, run(card, clock).unwrap_or_default()),
            ("Studio", studios.join(", ")),
            ("Genres", genres.join(", ")),
        ];
        let total = known(card.episodes.or(aired));
        let of = total.map(|n| format!(" of {n}{}", if known(card.episodes).is_some() { "" } else { " out" }));
        let part = total.map_or(0., |total| (card.progress as f64 / total as f64 * 100.).min(100.));
        let film = super::library::is_film(card.format.as_deref(), card.episodes);
        Self {
            format: format_name(card.format.as_deref()),
            seasons,
            status: status.and_then(airing_word),
            other_title: Some(romaji.unwrap_or(english)).filter(|name| *name != card.title).unwrap_or_default().into(),
            score: known(card.score).map(|score| tenths(score as f64 / 10.)),
            episodes: episode_count(status, aired, card.episodes),
            length: known(card.duration).map(|minutes| format!("{minutes} min")),
            coming: coming.then(|| format!("Ep {} {}", card.next_episode, clock.relative(card.next_airing_at))),
            synopsis: plain_text(card.description.as_deref().unwrap_or_default()),
            rows: rows.into_iter().filter(|(_, value)| !value.is_empty()).collect(),
            watched: (card.progress > 0)
                .then(|| (format!("Watched {}{}", card.progress, of.unwrap_or_default()), part)),
            play: Poster::of(card, clock).next.map(|episode| (episode, play_label(episode, started, film))),
        }
    }
}

fn run(card: &Card, clock: &Clock) -> Option<String> {
    let words = |date: StartDate| date_words(date.year, date.month, date.day);
    let start = clock.start_of(card);
    let Some(from) = words(start) else { return known(card.season_year).map(|year| year.to_string()) };
    let end = StartDate::read(&card.end_date);
    Some(match words(end) {
        _ if card.status.as_deref() == Some("RELEASING") => format!("{from} to now"),
        Some(to) if end != start => format!("{from} to {to}"),
        _ => from,
    })
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;

    use super::*;

    const NOW: i64 = 1_798_545_600;

    fn clock() -> Clock {
        Clock { now_millis: NOW * 1000, zone: TimeZone::UTC, hour24: false }
    }

    fn page(status: &str, progress: i64) -> Page {
        let facts = Facts { status: status.into(), format: "TV".into(), ..Facts::default() };
        Page { progress, facts, ..Page::default() }
    }

    fn episodes(count: i64) -> Vec<Episode> {
        (1..=count).map(|number| Episode { number, display: number, ..Episode::default() }).collect()
    }

    fn lead(page: &Page, episodes: &[Episode], skips_filler: bool) -> Lead {
        Watching { page, episodes, skips_filler: Some(skips_filler) }.lead(&clock())
    }

    fn play(episode: i64, label: &str, done: Option<f64>) -> Lead {
        Lead::Play { episode, label: label.into(), done }
    }

    #[test]
    fn the_main_button_plays_what_is_next() {
        let mut list = episodes(3);
        assert_eq!(lead(&page("FINISHED", 1), &list, false), play(2, "Play Ep 2", None));
        list[1].filler = "filler".into();
        assert_eq!(lead(&page("FINISHED", 1), &list, true), play(3, "Play Ep 3", None));
        let done = lead(&page("FINISHED", 3), &list, false);
        assert_eq!(done, Lead::Rewatch { label: "Rewatch from Ep 1", yes: "Restart from Ep 1" });
        let resume = Resume { episode: Some(2), position: 600., duration: Some(1200.), ..Resume::default() };
        let half = Page { resume: Some(resume), ..page("FINISHED", 1) };
        assert!(matches!(lead(&half, &list, false), Lead::Play { episode: 2, done: Some(0.5), .. }));
    }

    #[test]
    fn the_main_button_waits() {
        let mut list = episodes(2);
        list[1].air_date = Some(NOW + 86_400);
        let Lead::Wait { label, note } = lead(&page("RELEASING", 1), &list, false) else { panic!() };
        assert!(label.starts_with("Ep 2 out tomorrow"));
        assert_eq!(note, CAUGHT_UP);
        let none = lead(&page("NOT_YET_RELEASED", 0), &[], false);
        assert_eq!(none, Lead::Wait { label: "Not out yet".into(), note: "" });
        let undated = lead(&page("RELEASING", 2), &list, false);
        assert_eq!(undated, Lead::Wait { label: "No date for Ep 3 yet".into(), note: CAUGHT_UP });
    }

    #[test]
    fn a_dropped_season_is_passed_by() {
        let one = |id, status: &str, list_status| Season {
            id,
            ordinal: id,
            status: Some(status.into()),
            list_status,
            episodes: Some(12),
            ..Season::default()
        };
        let mut seasons =
            vec![one(1, "FINISHED", None), one(2, "FINISHED", Some(ListStatus::Dropped)), one(3, "FINISHED", None)];
        seasons[2].progress = 4;
        let next = NextSeason::after(1, &seasons).unwrap();
        assert_eq!((next.season.id, next.episode, next.label()), (3, 5, "Play next season · Ep 5".into()));
        assert!(next.plays(&[], 0));
        assert_eq!(NextSeason::after(3, &seasons), None);
        assert_eq!(NextSeason::after(9, &seasons), None);
    }

    #[test]
    fn dates_never_break() {
        assert_eq!(date_words(2024, 0, 5).as_deref(), Some("2024"));
        assert_eq!(date_words(2024, 2, 0).as_deref(), Some("Feb 2024"));
        assert_eq!(date_words(2024, 2, 30).as_deref(), Some("Mar 1, 2024"));
        assert_eq!([date_words(0, 1, 1), date_words(2024, 13, 1), date_words(99_999, 1, 1)], [None, None, None]);
        assert_eq!(date_words(2024, 1, i64::MAX), None);
    }

    #[test]
    fn reads_the_synopsis() {
        assert_eq!(synopsis("<b>One</b> &amp; two<br>3 < 4 &#39;x&#x27; &nope; &"), "One & two3 < 4 'x' &nope; &");
        assert_eq!(synopsis("a<!-- <i> -->b<unclosed"), "ab");
        assert_eq!(synopsis("é&eacute;&#0;&#99999999999;"), "éé&#0;&#99999999999;");
    }

    #[test]
    fn finds_the_trailer() {
        assert_eq!(youtube("https://youtu.be/abc_DEF-123?t=1"), Some("abc_DEF-123"));
        assert_eq!(youtube("https://x.y/watch?a=é&v=abcdef"), Some("abcdef"));
        assert_eq!(youtube("https://youtu.be/abc"), None);
    }

    #[test]
    fn scores_move_in_halves() {
        assert_eq!([score_at(0.), score_at(0.51), score_at(7.)], [5, 55, 100]);
        assert_eq!([score_key(0, "left"), score_key(95, "pageup"), score_key(5, "a")], [Some(0), Some(100), None]);
        assert_eq!(score_spoken(0), "Not rated");
    }

    #[test]
    fn quick_edit_stops_at_what_is_out() {
        let item = Shelved { progress: 3, episodes: Some(12), next_episode: Some(6), ..Shelved::default() };
        let item = Shelved { next_airing_at: Some(NOW + 60), airing: Some("RELEASING".into()), ..item };
        let edit = Edit::of(&item, NOW);
        assert_eq!((edit.fit(99), edit.fit(-1)), (5, 0));
        assert_eq!(edit.note(None, 5), "Episode 6 isn't out yet.");
        assert_eq!(edit.under(), "12 in total");
        assert_eq!(Edit::of(&Shelved { episodes: None, ..item.clone() }, NOW).under(), "5 out so far");
        assert_eq!(Edit::of(&Shelved::default(), NOW).under(), "");
        assert_eq!(Edit::typed("1a2٣345678"), "12345");
        assert_eq!(progress_to_send(3, 5), Some(Send::Watched(5)));
        assert_eq!(progress_to_send(3, 1), Some(Send::NotWatchedFrom(2)));
        assert_eq!(progress_to_send(3, 3), None);
    }

    #[test]
    fn saves_group_lists() {
        let own = vec!["A".to_string()];
        assert_eq!(words_to_save(" A ,", &own), None);
        assert_eq!(words_to_save("A, B b", &own), Some("[\"A\",\"B b\"]".into()));
        assert_eq!(words_to_save(" ", &own), Some(String::new()));
        assert_eq!(words_in(Some(&"broken".into())), Vec::<String>::new());
        assert_eq!([note_to_save(" ", ""), note_to_save("x", "x"), note_to_save("", "x")], [None, None, Some("")]);
    }

    #[test]
    fn sorts_related_by_kind() {
        let one = |id, format: &str| Season { id, format: Some(format.into()), ..Season::default() };
        let entries = [one(1, "OVA"), one(2, "MOVIE"), one(3, "OVA")];
        let related = Related::of(&entries).unwrap();
        assert_eq!(related.title(), "Related");
        let pills: Vec<_> = related.pills().into_iter().map(|(_, label, count)| (label, count)).collect();
        assert_eq!(pills, [("All".into(), 3), ("Film".into(), 1), ("OVAs".into(), 2)]);
        assert_eq!(related.shown(Some("OVA")).iter().map(|(_, own)| own.id).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(related.shown(Some("Gone")).len(), 3);
        assert_eq!(Related::of(&[]), None);
    }
}
