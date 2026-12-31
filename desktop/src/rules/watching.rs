use std::collections::HashSet;
use std::time::Duration;

use serde_json::{Value, json};

use crate::server::episodes::{Episode, Skip};
use crate::server::library::{After, Next, Pick};
use crate::server::settings::Prefs;
use crate::server::shows::{ListStatus, Season};
use crate::server::stream::{Health, Loaded, Sheet};
use crate::server::watching::{At, LookedAgain, Offline, SavedPlace, Stage, Step};
use crate::server::{Fault, Trouble};

const BEAT: i64 = 10_000;
const LONGEST_STEP: f64 = 2.;
const STILL: f64 = 1.;
const COUNTDOWN: i64 = 5;
const SECOND: i64 = 1000;
const MINUTE: i64 = 60_000;

const CLOCK_FROM: i64 = 20;
const SEARCH_LONG: i64 = 8;
const SEARCH_STUCK: i64 = 60;
const STALLED: i64 = 12;
const STALLED_LONG: i64 = 20;

const MOVED: f64 = 0.1;
const STUCK: i64 = 15_000;
const STUCK_SEEKING: i64 = 45_000;
const STUCK_STARTING: i64 = 45_000;
const REOPENS: u32 = 2;
const REOPENS_APART: i64 = 60_000;

const WATCHED_SHARE: f64 = 0.9;
const ENDING_FLOOR: f64 = 0.7;
const LONGEST_NAME: usize = 150;

pub const SETTINGS_AGAIN: Duration = Duration::from_secs(5);
pub const STAGE_EVERY: Duration = Duration::from_secs(1);
pub const HEALTH_EVERY: Duration = Duration::from_secs(5);
pub const UP_NEXT_EVERY: Duration = Duration::from_secs(2 * 60);
pub const LOOK_AGAIN_EVERY: Duration = Duration::from_secs(5 * 60);
pub const SUBTITLES_WAIT: Duration = Duration::from_secs(5);
pub const SAVED_PLACE_WAIT: Duration = Duration::from_millis(1500);
const OPEN_AGAIN: Duration = Duration::from_secs(1);
const READ_AGAIN: Duration = Duration::from_secs(5);

pub const LOADING_SUBTITLES: &str = "Loading subtitles…";
pub const STOPPED: &str = "Playback stopped unexpectedly.";
pub const STOPPED_SHORT: &str = "Playback stopped";
pub const SAME_RELEASE: &str = "Nothing better found, so this release stays.";
pub const UNREADABLE: &str =
    "Yoru can't read this part of the file. The drive may be away, or the file isn't complete.";
pub const SAVED_UNREADABLE: &str = "This saved episode couldn't be read.";
pub const SAVED_MISSING: &str = "This episode isn't saved on this device";
pub const LOOKS_AGAIN: &str = "Yoru looks again every few minutes while this page is open.";
pub const RAW_NOTE: &str = "A raw broadcast is seeding now. It has no subtitles.";
pub const RAW_ANYWAY: &str = "Watch the raw anyway";
pub const DOWNLOAD_INSTEAD: &str = "Download it instead and watch later";
pub const DOWNLOAD_QUEUED: &str = "Queued · open Downloads";
pub const SLEPT: &str = "Paused by the sleep timer";
pub const STILL_WATCHING: &str = "Still watching?";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Habits {
    pub start_playing: bool,
    pub next_by_itself: bool,
    pub skip_filler: bool,
    pub ask_score: bool,
    pub still_watching: usize,
}

impl Habits {
    pub fn read(prefs: &Prefs) -> Self {
        Self {
            start_playing: prefs.on("playback.autoplay"),
            next_by_itself: prefs.on("playback.autonext"),
            skip_filler: prefs.on("playback.skip_filler"),
            ask_score: prefs.on("playback.ask_score"),
            still_watching: prefs.number("playback.still_watching").try_into().unwrap_or_default(),
        }
    }
}

pub fn resume_from(start_at: f64, live: Option<f64>, ended: bool) -> f64 {
    live.filter(|at| *at > 0. && !ended).unwrap_or(start_at)
}

pub fn opens_playing(start_playing: bool, carried: bool, ended: bool) -> bool {
    start_playing || carried && !ended
}

#[derive(Clone, Debug)]
pub struct Progress {
    anime_id: i64,
    episode: i64,
    position: f64,
    duration: f64,
    last: f64,
    saved: f64,
    played: f64,
    finished: bool,
    due: i64,
}

impl Progress {
    pub fn new(anime_id: i64, episode: i64, start_at: f64, now: i64) -> Self {
        Self {
            anime_id,
            episode,
            position: start_at,
            duration: 0.,
            last: start_at,
            saved: start_at,
            played: 0.,
            finished: false,
            due: now + BEAT,
        }
    }

    pub fn moved(&mut self, position: f64, duration: f64) {
        if !position.is_finite() {
            return;
        }
        let step = position - self.last;
        if step > 0. && step < LONGEST_STEP {
            self.played += step;
        }
        self.last = position;
        if duration > 0. {
            self.position = position;
            self.duration = duration;
        }
    }

    pub fn sought(&mut self, to: f64) {
        self.last = to;
    }

    pub fn rests(&mut self, position: f64, duration: f64) {
        if position.is_finite() && duration > 0. {
            (self.last, self.position, self.duration) = (position, position, duration);
        }
    }

    pub fn beat(&mut self, playing: bool, now: i64) -> Option<At> {
        if now < self.due {
            return None;
        }
        self.due += ((now - self.due) / BEAT + 1) * BEAT;
        if playing { self.changed(false) } else { None }
    }

    pub fn changed(&mut self, paused: bool) -> Option<At> {
        self.report(self.position, paused, false, false)
    }

    pub fn ended(&mut self) -> Option<At> {
        self.report(self.duration, true, true, false)
    }

    pub fn left(&mut self, paused: bool) -> Option<At> {
        if self.finished { None } else { self.report(self.position, paused, true, true) }
    }

    fn report(&mut self, position: f64, paused: bool, last: bool, leaving: bool) -> Option<At> {
        if self.duration <= 0. {
            return None;
        }
        let still = leaving && self.played < STILL && (position - self.saved).abs() < STILL;
        let played = std::mem::take(&mut self.played);
        self.saved = position;
        self.finished = last;
        let (anime_id, episode, duration) = (self.anime_id, self.episode, self.duration);
        Some(At { anime_id, episode, position, duration, played, paused, last, still })
    }
}

pub fn place_not_saved(fault: &Fault) -> Option<String> {
    let lost = "Couldn't save your place in this episode.";
    if !fault.details.full_drive.is_empty() {
        return Some(format!("{lost} {}.", fault.details.full_drive));
    }
    let failed = fault.status == 502 && !fault.details.error.is_empty();
    failed.then(|| format!("{lost} Check the free space on {}.", crate::here::the_pc()))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sleep {
    #[default]
    Off,
    At {
        at: i64,
        minutes: i64,
    },
    EndOfEpisode,
    Fired,
}

impl Sleep {
    pub const MINUTES: [i64; 4] = [15, 30, 45, 60];

    pub fn after(minutes: i64, now: i64) -> Self {
        Self::At { at: now + minutes * MINUTE, minutes }
    }

    pub fn fires(&mut self, now: i64) -> bool {
        let due = matches!(self, Self::At { at, .. } if *at <= now);
        if due {
            *self = Self::Fired;
        }
        due
    }

    pub fn episode_ended(&mut self) {
        if *self == Self::EndOfEpisode {
            *self = Self::Fired;
        }
    }

    pub fn woken(&mut self) {
        if *self == Self::Fired {
            *self = Self::Off;
        }
    }

    pub fn fired(self) -> bool {
        self == Self::Fired
    }

    pub fn holds_start(self, was_playing: bool, alone: &Unattended) -> bool {
        self.fired() && (was_playing || !alone.0.is_empty())
    }

    pub fn minutes_left(self, now: i64) -> Option<i64> {
        let Self::At { at, .. } = self else { return None };
        Some((at - now + MINUTE / 2).div_euclid(MINUTE).max(1))
    }

    pub fn words(self, now: i64) -> String {
        match self.minutes_left(now) {
            Some(left) => format!("{left} min left"),
            None if self == Self::EndOfEpisode => "End of episode".into(),
            None => "Off".into(),
        }
    }

    pub fn note(self, now: i64) -> Option<String> {
        self.minutes_left(now).map(|left| format!("Pauses in {left} min, on any episode."))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unattended(Vec<Pick>);

impl Unattended {
    pub fn touched(&mut self) {
        self.0.clear();
    }

    pub fn run(&self) -> &[Pick] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Countdown,
    Card,
    Button,
    Key,
    Media,
}

impl By {
    pub fn word(self) -> &'static str {
        match self {
            Self::Countdown => "countdown",
            Self::Card => "card",
            Self::Button => "button",
            Self::Key => "key",
            Self::Media => "media",
        }
    }
}

pub fn go_next(by: By, to: &Pick, playing_or_ended: bool, sleep: &mut Sleep, alone: &mut Unattended) -> bool {
    if by == By::Countdown {
        alone.0.push(to.clone());
    } else {
        alone.touched();
        sleep.woken();
    }
    matches!(by, By::Countdown | By::Card) || playing_or_ended
}

fn in_hand(episode: &Episode) -> bool {
    episode.on_disk || episode.local
}

fn unaired(episode: &Episode, now: i64) -> bool {
    episode.air_date.is_some_and(|at| at != 0 && at.saturating_mul(1000) > now) && !in_hand(episode)
}

fn not_out(list: &[Episode], now: i64) -> HashSet<i64> {
    let mut out = HashSet::new();
    for e in list {
        let dated = e.air_date.is_some_and(|at| at != 0);
        let here = e.watched || in_hand(e) || e.found;
        if unaired(e, now) || !out.is_empty() && !dated && !here {
            out.insert(e.number);
        }
    }
    out
}

pub fn previous(list: &[Episode], episode: i64, now: i64) -> Option<&Episode> {
    list.iter().rfind(|e| e.number < episode && !unaired(e, now))
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Show<'a> {
    pub id: i64,
    pub episode: i64,
    pub total: i64,
    pub airing: bool,
    pub episodes: &'a [Episode],
    pub seasons: &'a [Season],
    pub next_season_episodes: &'a [Episode],
    pub after: Option<&'a After>,
    pub skip_filler: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Follows<'a> {
    Listed(&'a Next),
    Episode(&'a Episode),
    Season(&'a Season, i64),
    Upcoming(&'a Episode),
    Undated,
    Finale(Option<&'a Season>),
    #[default]
    Nothing,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ahead<'a> {
    pub follows: Follows<'a>,
    pub needs_episodes_of: Option<i64>,
    id: i64,
    total: i64,
    film: bool,
    last: bool,
    only_filler: bool,
    missing: bool,
    replayed: bool,
    next: Option<&'a Episode>,
    listed: Option<&'a Episode>,
    then: Option<&'a Next>,
}

fn season_name(season: &Season) -> &str {
    let english = season.english.as_deref().unwrap_or_default();
    [season.title.as_str(), english, &season.romaji].into_iter().find(|name| !name.is_empty()).unwrap_or_default()
}

fn season_word(season: &Season) -> &'static str {
    match season.format.as_deref() {
        Some("MOVIE") => "film",
        None | Some("" | "TV" | "TV_SHORT") => "season",
        Some(_) => "part",
    }
}

fn shown_number(episode: &Episode) -> i64 {
    if episode.display == 0 { episode.number } else { episode.display }
}

fn episode_title(episode: &Episode) -> Option<&str> {
    [&episode.title_en, &episode.title_ja].into_iter().filter_map(|t| t.as_deref()).find(|t| !t.is_empty())
}

fn begun(season: &Season) -> bool {
    let total = season.episodes.unwrap_or_default();
    season.list_status != Some(ListStatus::Completed) && season.progress > 0 && (total == 0 || season.progress < total)
}

fn next_season<'a>(show: &Show<'a>) -> Option<&'a Season> {
    let this = show.seasons.iter().find(|s| s.id == show.id)?;
    let fits = |s: &&Season| {
        s.ordinal > this.ordinal
            && s.status.as_deref() != Some("CANCELLED")
            && s.list_status != Some(ListStatus::Dropped)
    };
    show.seasons.iter().filter(fits).min_by_key(|s| s.ordinal)
}

fn season_start(season: &Season, list: &[Episode], now: i64) -> i64 {
    let next = season.progress + 1;
    let out = || list.iter().any(|e| e.number == next) && !not_out(list, now).contains(&next);
    let goes_on = begun(season) && (season.status.as_deref() == Some("FINISHED") || out());
    if goes_on { next } else { 1 }
}

impl<'a> Ahead<'a> {
    pub fn new(show: &Show<'a>, now: i64) -> Self {
        let missing = &not_out(show.episodes, now);
        let later = |out: bool| {
            let fits = move |e: &&Episode| e.number > show.episode && missing.contains(&e.number) != out;
            show.episodes.iter().filter(fits)
        };
        let unwanted = |e: &Episode| show.skip_filler && (e.filler == "filler" || e.recap);
        let next = later(true).find(|e| !unwanted(e));
        let upcoming = later(false).next().filter(|_| next.is_none());
        let only_filler = next.is_none() && !show.airing && later(true).next().is_some();
        let last = upcoming.is_none() && (show.total > 0 && show.episode >= show.total || only_filler);
        let listed = show.after.filter(|after| after.from_list).and_then(|after| after.next.as_ref());
        let finale = listed.is_none() && next.is_none() && last;
        let sequel = next_season(show).filter(|_| finale);
        let out = |s: &&Season| matches!(s.status.as_deref(), Some("RELEASING" | "FINISHED"));
        let follows = match (listed, next, upcoming) {
            (Some(listed), ..) => Follows::Listed(listed),
            (_, Some(next), _) => Follows::Episode(next),
            (.., Some(upcoming)) => Follows::Upcoming(upcoming),
            _ if finale => match sequel.filter(out) {
                Some(season) => Follows::Season(season, season_start(season, show.next_season_episodes, now)),
                None => Follows::Finale(sequel),
            },
            _ if show.airing && !show.episodes.is_empty() => Follows::Undated,
            _ => Follows::Nothing,
        };
        let mut ahead = Self {
            follows,
            needs_episodes_of: sequel.filter(|s| begun(s)).map(|s| s.id),
            id: show.id,
            total: show.total,
            film: show.seasons.iter().find(|s| s.id == show.id).is_some_and(|s| s.format.as_deref() == Some("MOVIE")),
            last,
            only_filler,
            missing: false,
            replayed: show.episodes.iter().any(|e| e.number > show.episode && e.watched),
            next,
            listed: listed
                .filter(|l| l.anime_id == show.id)
                .and_then(|l| show.episodes.iter().find(|e| e.number == l.episode)),
            then: show.after.and_then(|after| after.then.as_ref()),
        };
        let without = show.after.and_then(|after| after.no_release.as_ref());
        ahead.missing = without.is_some() && ahead.goal().as_ref() == without;
        ahead
    }

    pub fn to_save(&self) -> Option<i64> {
        match self.follows {
            Follows::Listed(next) if next.anime_id == self.id => Some(next.episode),
            Follows::Episode(next) | Follows::Upcoming(next) => Some(next.number),
            _ => None,
        }
    }

    pub fn goal(&self) -> Option<Pick> {
        let (anime_id, episode) = match self.follows {
            Follows::Listed(next) => (next.anime_id, next.episode),
            Follows::Episode(next) => (self.id, next.number),
            Follows::Season(season, from) => (season.id, from),
            _ => return None,
        };
        Some(Pick { anime_id, episode })
    }

    pub fn asks_score(&self, habits: &Habits, scored: bool) -> bool {
        self.last && habits.ask_score && !scored
    }

    pub fn button_words(&self) -> Option<String> {
        Some(match self.follows {
            Follows::Listed(next) if next.anime_id == self.id => {
                format!("Next: Episode {}", self.listed.map_or(next.episode, shown_number))
            }
            Follows::Listed(next) => format!("Up next: {} · Ep {}", next.title, next.episode),
            Follows::Episode(next) => format!("Next: Episode {}", shown_number(next)),
            Follows::Season(season, from) => format!("Next: {} · Ep {from}", season_name(season)),
            _ => return None,
        })
    }

    pub fn finished_words(&self) -> String {
        match self.total {
            _ if self.film => "You finished the film".into(),
            total if total > 1 && !self.only_filler => format!("You watched all {total} episodes"),
            _ => "You finished it".into(),
        }
    }

    fn word(&self) -> &'static str {
        match self.follows {
            Follows::Listed(_) => "up next list",
            Follows::Episode(_) => "up next",
            Follows::Season(..) => "next season",
            Follows::Upcoming(_) => "airs later",
            Follows::Undated => "no date yet",
            Follows::Finale(_) => "finale",
            Follows::Nothing => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Around {
    pub auto_next: bool,
    pub asking_up_next: bool,
    pub window_open: bool,
    pub small: bool,
    pub sleep: Sleep,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ended {
    at: i64,
    pub asked: Vec<Pick>,
    pub rating: bool,
    held_back: bool,
    counting: Option<(&'static str, Pick, i64)>,
}

impl Ended {
    pub fn new(ahead: &Ahead, habits: &Habits, auto_next: bool, scored: bool, alone: &Unattended, now: i64) -> Self {
        let tired = auto_next && habits.still_watching > 0 && alone.0.len() >= habits.still_watching;
        Self {
            at: now,
            asked: if tired { alone.0.clone() } else { Vec::new() },
            rating: ahead.asks_score(habits, scored),
            ..Self::default()
        }
    }

    pub fn asks_if_watching(&self, ahead: &Ahead) -> bool {
        !self.asked.is_empty() && ahead.goal().is_some()
    }

    pub fn seconds_left(&mut self, ahead: &Ahead, around: &Around, now: i64) -> Option<i64> {
        self.held_back |= ahead.missing && !around.asking_up_next;
        let Some(goal) = self.card_goal(ahead).filter(|_| self.counts(ahead, around)) else {
            self.counting = None;
            return None;
        };
        let word = ahead.word();
        let same = self.counting.take().filter(|(was, to, _)| *was == word && *to == goal);
        let since = same.map_or(now, |(.., since)| since);
        self.counting = Some((word, goal, since));
        Some((COUNTDOWN - (now - since) / SECOND).max(0))
    }

    fn counts(&self, ahead: &Ahead, around: &Around) -> bool {
        let asleep = matches!(around.sleep, Sleep::Fired | Sleep::EndOfEpisode);
        let just_aired = matches!(ahead.follows, Follows::Episode(next) if unaired(next, self.at));
        around.auto_next
            && !ahead.missing
            && !self.held_back
            && !asleep
            && self.asked.is_empty()
            && !(self.rating && !around.small)
            && !around.window_open
            && !just_aired
    }

    fn card_goal(&self, ahead: &Ahead) -> Option<Pick> {
        match ahead.follows {
            Follows::Season(season, _) => Some(Pick { anime_id: season.id, episode: 0 }),
            _ => ahead.goal(),
        }
    }

    pub fn note(&self, ahead: &Ahead, auto_next: bool, episodes: usize, alone: &Unattended) -> Value {
        let list = match ahead.follows {
            Follows::Listed(next) => format!("{}-{}", next.anime_id, next.episode),
            _ => "none".into(),
        };
        json!({
            "card": ahead.word(),
            "next": ahead.next.map_or(json!("none"), |next| json!(next.number)),
            "list": list,
            "autoNext": auto_next,
            "episodes": episodes,
            "unattended": alone.0.len(),
        })
    }

    pub fn cleared_note(&self, by: &str, now: i64) -> Value {
        json!({ "by": by, "afterMs": now - self.at })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spoilers {
    pub hide_until_watched: bool,
    pub revealed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picture<'a> {
    pub link: &'a str,
    pub poster: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card<'a> {
    pub title: String,
    pub line: Option<String>,
    pub then: Option<String>,
    pub notes: Vec<&'static str>,
    pub picture: Option<Picture<'a>>,
    pub play: bool,
}

const NO_RELEASE: &str = "No release found yet.";
const SLEEP_STOPPED: &str = "The sleep timer stopped auto next.";
const HOST_PICKS: &str = "The host picks what plays next.";
const FILLER_LEFT: &str = "Only filler is left in this one.";

fn picture(link: Option<&str>, poster: bool) -> Option<Picture<'_>> {
    link.filter(|link| !link.is_empty()).map(|link| Picture { link, poster })
}

pub fn close_words(counting: bool) -> &'static str {
    if counting { "Cancel" } else { "Dismiss" }
}

pub fn small_asked(run: usize) -> String {
    format!("Paused after {run} episode{}", if run == 1 { "" } else { "s" })
}

pub fn small_line(card: &Card, left: Option<i64>, show: &str) -> String {
    if card.notes.contains(&HOST_PICKS) {
        return HOST_PICKS.into();
    }
    match left {
        Some(1) => "Plays in 1 second".into(),
        Some(left) => format!("Plays in {left} seconds"),
        None => card.notes.first().copied().unwrap_or(show).into(),
    }
}

impl<'a> Ahead<'a> {
    pub fn card(&self, spoilers: Spoilers, around: &Around, host_picks: bool) -> Option<Card<'a>> {
        let hides = |id: i64, number: i64, spoiler: bool| {
            let is_next = id == self.id && self.next.is_some_and(|next| next.number == number);
            spoiler && !spoilers.revealed && (spoilers.hide_until_watched || !is_next)
        };
        let mut card = match self.follows {
            Follows::Listed(next) => {
                let named = !next.episode_title.is_empty() && !hides(next.anime_id, next.episode, next.spoiler);
                let own = self.listed.filter(|e| !hides(self.id, e.number, e.spoiler));
                let elsewhere = next.anime_id != self.id;
                Card {
                    line: Some(if named { &next.episode_title } else { "From your Up next list" }.to_string()),
                    then: self.then.map(|then| format!("Then {} · Ep {}", then.title, then.episode)),
                    picture: match elsewhere {
                        true => picture(next.cover.as_deref(), true),
                        false => picture(own.and_then(|e| e.still.as_deref()), false),
                    },
                    title: self.button_words()?,
                    ..Card::default()
                }
            }
            Follows::Episode(next) => {
                let open = !hides(self.id, next.number, next.spoiler);
                Card {
                    title: self.button_words()?,
                    line: episode_title(next).filter(|_| open).map(str::to_string),
                    picture: picture(next.still.as_deref().filter(|_| open), false),
                    ..Card::default()
                }
            }
            Follows::Season(season, from) => Card {
                title: format!("Next {}", season_word(season)),
                line: Some(match season.episodes {
                    Some(1) => season_name(season).to_string(),
                    _ => format!("{} · Episode {from}", season_name(season)),
                }),
                then: self.only_filler.then(|| FILLER_LEFT.to_string()),
                picture: picture(season.cover.as_deref(), true),
                ..Card::default()
            },
            _ => return None,
        };
        let stopped = around.sleep.fired() && around.auto_next;
        let notes = [(self.missing, NO_RELEASE), (stopped, SLEEP_STOPPED), (host_picks, HOST_PICKS)];
        card.notes = notes.into_iter().filter(|(on, _)| *on).map(|(_, words)| words).collect();
        card.play = !host_picks;
        Some(card)
    }

    pub fn over(&self, airs: Option<&str>) -> Option<Over> {
        let (sequel, more) = match self.follows {
            Follows::Upcoming(_) | Follows::Undated => (None, true),
            Follows::Finale(sequel) => (sequel, false),
            _ => return None,
        };
        let heading = match sequel {
            _ if more => "Up next",
            Some(_) if self.film => "End of the film",
            Some(_) => "Season finale",
            None => "The end",
        };
        let title = match (self.follows, sequel) {
            (Follows::Upcoming(next), _) => {
                format!("Episode {} airs {}", shown_number(next), airs.unwrap_or("later"))
            }
            (Follows::Undated, _) => "No date for the next episode yet".into(),
            (_, Some(season)) => match season.year.filter(|year| *year != 0) {
                Some(year) => format!("{} · coming {year}", season_name(season)),
                None => format!("{} · announced", season_name(season)),
            },
            _ if self.film => "You've seen it all.".into(),
            _ if self.only_filler => "Only filler is left.".into(),
            _ => "You've seen every episode.".into(),
        };
        Some(Over {
            heading,
            title,
            note: (self.only_filler && sequel.is_some()).then_some(FILLER_LEFT),
            plan: sequel.filter(|s| !s.on_list).map(|s| s.id),
            alert: if more { Some(self.id) } else { sequel.map(|s| s.id) },
            alert_words: if more { "Tell me when it's out" } else { "Tell me when it starts" },
            alerted: sequel.is_some_and(|s| s.alerts),
            more_like_this: !more && sequel.is_none(),
        })
    }

    pub fn no_next(&self, airs: Option<&str>) -> Option<String> {
        match self.follows {
            Follows::Upcoming(_) => self.over(airs).map(|over| over.title),
            Follows::Finale(_) if !self.film => Some("This is the last episode".into()),
            _ => None,
        }
    }

    pub fn asks(&self, run: &[Pick]) -> bool {
        !run.is_empty() && self.goal().is_some()
    }

    pub fn small_over(&self, airs: Option<&str>) -> Option<String> {
        let over = self.over(airs)?;
        Some(if matches!(self.follows, Follows::Finale(_)) { self.finished_words() } else { over.title })
    }

    pub fn still_watching(&self, run: &[Pick]) -> StillWatching {
        let marked: Vec<_> = run.iter().filter(|e| !self.replayed || e.anime_id != self.id).collect();
        let mut spans: Vec<Span> = Vec::new();
        for e in &marked {
            match spans.iter_mut().find(|span| span.anime_id == e.anime_id) {
                Some(span) => {
                    span.from = span.from.min(e.episode);
                    span.through = span.through.max(e.episode);
                }
                None => spans.push(Span { anime_id: e.anime_id, from: e.episode, through: e.episode }),
            }
        }
        let unmark = match (spans.as_slice(), marked.len()) {
            ([], _) => None,
            ([one], 1) => Some(format!("episode {}", one.from)),
            ([one], _) => Some(format!("episodes {}–{}", one.from, one.through)),
            (_, count) => Some(format!("these {count}")),
        };
        let (count, many) = (run.len(), if run.len() == 1 { "" } else { "s" });
        StillWatching {
            line: format!("Paused after {count} episode{many} in a row with no one touching anything."),
            unmark: unmark.map(|what| format!("Didn't see them? Unmark {what}")),
            spans,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Over {
    pub heading: &'static str,
    pub title: String,
    pub note: Option<&'static str>,
    pub plan: Option<i64>,
    pub alert: Option<i64>,
    pub alert_words: &'static str,
    pub alerted: bool,
    pub more_like_this: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub anime_id: i64,
    pub from: i64,
    pub through: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StillWatching {
    pub line: String,
    pub unmark: Option<String>,
    pub spans: Vec<Span>,
}

pub const STARTING_STEPS: [&str; 3] = ["Find a release", "Connect", "Load"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Starting {
    pub step: usize,
    pub words: String,
    pub clock: Option<String>,
    pub stuck: Option<String>,
}

fn people(count: i64) -> String {
    if count == 1 { "1 person".into() } else { format!("{count} people") }
}

fn stage_words(stage: &Stage, so_far: &str) -> Option<(usize, String)> {
    let connected = || {
        let arrived = if stage.bytes == 0 { String::new() } else { format!(", {so_far} so far") };
        let who = people(stage.peers);
        format!("Connected to {who} sharing this release{arrived}. This usually takes a few seconds.")
    };
    let (step, words) = match stage.step {
        Step::Files => (1, "Found a release. Asking the people sharing it for its list of files."),
        Step::Checking => (1, "Checking the part already on this computer."),
        Step::Data if stage.peers != 0 => return Some((1, connected())),
        Step::Data if stage.asked => (1, "Looking for people sharing this release. No one has answered yet."),
        Step::Data => (1, "Connecting to the people sharing this release."),
        Step::Slow => {
            (1, "This release downloads slower than the episode plays. Checking whether another one is faster.")
        }
        Step::Start => {
            (2, "Reading the start of the episode. A large release on a slow connection can take a few minutes.")
        }
        Step::Search | Step::Other => return None,
    };
    Some((step, words.to_string()))
}

impl Starting {
    fn new(step: usize, words: String, seconds: i64) -> Self {
        let clock = (seconds >= CLOCK_FROM).then(|| format!("{}:{:02}", seconds / 60, seconds % 60));
        Self { step, words, clock, stuck: None }
    }

    pub fn finding(stage: &Stage, found: bool, episode: i64, so_far: &str, seconds: i64) -> Self {
        if let Some((step, words)) = stage_words(stage, so_far) {
            return Self::new(step, words, seconds);
        }
        if found {
            return Self::new(2, format!("Opening Episode {episode}."), seconds);
        }
        let words = if seconds < SEARCH_LONG {
            format!("Checking release sites for Episode {episode}.")
        } else {
            "Still checking release sites. Sites limit how fast we can search, so this can take a minute.".into()
        };
        let stuck = (seconds >= SEARCH_STUCK).then(|| format!("Still searching for Episode {episode}"));
        Self { stuck, ..Self::new(0, words, seconds) }
    }

    pub fn loading(health: Option<&Health>, speed: &str, seconds: i64) -> Self {
        let words = match health.filter(|h| seconds > STALLED && !h.complete) {
            Some(h) if h.peers > 0 => format!("Loading the first seconds: {speed} from {}.", people(h.peers)),
            Some(_) => "Loading the first seconds. No one sharing this release is sending right now.".into(),
            None => "Loading the first seconds of the episode.".into(),
        };
        Self::new(2, words, seconds)
    }
}

pub fn wants_health(seconds: i64) -> bool {
    seconds > STALLED
}

pub fn offers_download(health: Option<&Health>, seconds: i64) -> bool {
    seconds > STALLED_LONG && health.is_some_and(|h| h.slow)
}

pub fn buffering_words(yoru_gone: bool, health: Option<&Health>, speed: &str, seconds: i64) -> Option<String> {
    if yoru_gone {
        return Some("Can't reach Yoru. The episode carries on by itself once it answers.".into());
    }
    wants_health(seconds).then(|| match health.filter(|h| !h.complete) {
        None => "Buffering…".into(),
        Some(h) if h.peers > 0 => format!("Buffering: {speed} from {}", people(h.peers)),
        Some(_) => "Buffering: no one sharing this release is sending right now".into(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Play,
    TryAgain,
    AnotherRelease,
    OtherEpisodes,
    QualitySettings,
    AddSite,
    PlayHere,
    ChangePlayer,
}

impl Button {
    pub fn words(self) -> &'static str {
        match self {
            Self::Play => "Play",
            Self::TryAgain => "Try again",
            Self::AnotherRelease => "Try another release",
            Self::OtherEpisodes => "Other episodes",
            Self::QualitySettings => "Quality settings",
            Self::AddSite => "Add a release site",
            Self::PlayHere => "Play here instead",
            Self::ChangePlayer => "Change player",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub words: String,
    pub raw: Option<String>,
    pub not_out: bool,
    pub elsewhere: Option<&'static str>,
    pub buttons: Vec<Button>,
}

impl Refused {
    pub fn new(fault: &Fault, again: Option<&LookedAgain>, episode: i64, host: bool, raw_allowed: bool) -> Self {
        let told = &fault.details;
        let again = again.filter(|_| told.not_out);
        let ready = again.is_some_and(|a| a.ready);
        let flag = |first: bool, now: fn(&LookedAgain) -> bool| !ready && (first || again.is_some_and(now));
        let unaired = !ready && again.map_or(told.unaired, |a| a.unaired);
        let raw = again.map(|a| &a.raw_title).filter(|title| !title.is_empty()).unwrap_or(&told.raw_title);
        let code = if ready { "" } else { told.code.as_str() };
        let words = match again {
            Some(_) if ready => format!("Episode {episode} is out now."),
            Some(a) if !a.error.is_empty() => a.error.clone(),
            _ => fault.words.clone(),
        };
        let elsewhere = (code == "no-sites" && !host).then_some("Add one on the computer Yoru runs on.");
        let first = if ready { Button::Play } else { Button::TryAgain };
        let buttons = match code {
            "no-sites" if !host => vec![Button::TryAgain],
            "no-sites" => vec![Button::AddSite, Button::TryAgain],
            "player-failed" => vec![Button::PlayHere, Button::ChangePlayer, Button::TryAgain],
            _ if fault.trouble == Trouble::Unreachable => vec![Button::TryAgain, Button::OtherEpisodes],
            _ if unaired => vec![first, Button::AnotherRelease, Button::OtherEpisodes],
            _ => vec![first, Button::AnotherRelease, Button::OtherEpisodes, Button::QualitySettings],
        };
        Self {
            words: capital(&words),
            raw: flag(told.raw_available, |a| a.raw_available).then(|| raw.clone()).filter(|_| !raw_allowed),
            not_out: flag(told.not_out, |a| a.not_out),
            elsewhere,
            buttons,
        }
    }
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

pub fn open_again(failed: u32) -> Option<Duration> {
    (failed == 1).then_some(OPEN_AGAIN)
}

pub fn read_again(still_playing: bool) -> Option<Duration> {
    still_playing.then_some(READ_AGAIN)
}

pub fn resumes(was_playing: bool, room_playing: Option<bool>, slept_before: bool, sleep: Sleep) -> bool {
    was_playing && room_playing != Some(false) && (slept_before || !sleep.fired())
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    pub position: f64,
    pub running: bool,
    pub seeking: bool,
    pub arriving: bool,
}

#[derive(Clone, Debug)]
pub struct Watchdog {
    opened: i64,
    at: Option<f64>,
    since: i64,
    played: bool,
    reopens: u32,
    reopened: Option<i64>,
}

impl Watchdog {
    pub fn new(now: i64) -> Self {
        Self { opened: now, at: None, since: now, played: false, reopens: 0, reopened: None }
    }

    pub fn stuck(&mut self, seen: &Seen, now: i64) -> bool {
        let moved = self.at.is_none_or(|at| (seen.position - at).abs() > MOVED);
        if !seen.running || moved {
            self.played |= !seen.seeking && self.at.is_some_and(|at| seen.position > at);
            self.at = Some(seen.position);
            self.since = now;
            return false;
        }
        let patience = if seen.seeking { STUCK_SEEKING } else { STUCK };
        let starting = !self.played && now - self.opened < STUCK_STARTING;
        let tried = self.reopens >= REOPENS || self.reopened.is_some_and(|at| now - at < REOPENS_APART);
        !starting && !seen.arriving && !tried && now - self.since >= patience
    }

    pub fn reopened(&mut self, now: i64) {
        self.reopens += 1;
        self.reopened = Some(now);
        self.since = now;
    }
}

pub fn has_arrived(loaded: &Loaded, position: f64) -> bool {
    loaded.complete || loaded.ranges.iter().any(|(from, to)| *from <= position + 0.5 && *to >= position + 5.)
}

pub fn loaded_again(loaded: Option<&Loaded>, paused: bool) -> Option<Duration> {
    match loaded {
        None => Some(Duration::from_secs(10)),
        Some(loaded) if loaded.complete => None,
        Some(_) => Some(Duration::from_secs(if paused { 12 } else { 4 })),
    }
}

pub fn previews_again(sheet: &Sheet, since_open: Duration) -> Option<Duration> {
    let new = !sheet.ready && since_open < Duration::from_secs(20);
    match sheet {
        _ if sheet.interval == 0. || sheet.ready && !sheet.partial => None,
        _ if sheet.working || new => Some(Duration::from_millis(1500)),
        _ => Some(Duration::from_secs(15)),
    }
}

pub fn screenshot_name(show: &str, episode: &str, seconds: f64) -> String {
    let all = seconds.max(0.) as i64;
    let at = format!("{}m{:02}s", all / 60, all % 60);
    let whole = [show, episode, &at].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" - ");
    let bad = |c: char| c.is_control() || c.is_whitespace() || c == '\u{feff}' || r#"\/:*?"<>|"#.contains(c);
    let clean = whole.split(bad).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    let mut length = 0;
    let fits = |c: &char| {
        length += c.len_utf16();
        length <= LONGEST_NAME
    };
    format!("{}.png", clean.chars().take_while(fits).collect::<String>())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SavedCopy<'a> {
    pub start_at: f64,
    pub saved_at: i64,
    pub watched_at: &'a str,
    pub skips: &'a [Skip],
}

impl SavedCopy<'_> {
    pub fn finished(&self, position: f64, duration: f64) -> bool {
        if duration <= 0. {
            return false;
        }
        let share = self.watched_at.trim().parse::<f64>().unwrap_or_default();
        if share > 0. && share <= 1. {
            return position / duration >= share;
        }
        let endings = self.skips.iter().filter(|s| matches!(s.kind.as_str(), "ed" | "mixed-ed")).map(|s| s.start);
        let ending = endings.fold(f64::INFINITY, f64::min);
        let known = self.watched_at == "ed" && ending >= duration * ENDING_FLOOR && ending < duration;
        position >= if known { ending } else { duration * WATCHED_SHARE }
    }

    pub fn resume(&self, kept: Option<&Offline>, there: Option<&SavedPlace>, answered: i64) -> f64 {
        let kept_at = kept.map_or(0, |kept| kept.at);
        if let Some((position, _)) =
            there.and_then(|t| t.position.map(|at| (at, t.ago))).filter(|(_, ago)| answered - ago > kept_at)
        {
            return position;
        }
        match kept.filter(|kept| kept.at >= self.saved_at) {
            None => self.start_at,
            Some(kept) if self.finished(kept.position, kept.duration) => 0.,
            Some(kept) => kept.position,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    pub place: Offline,
    pub unsent: bool,
}

impl Kept {
    pub fn add(&self, at: &At, skips: &[Skip], now: i64) -> Self {
        let ending = skips.iter().find(|s| matches!(s.kind.to_ascii_lowercase().as_str(), "ed" | "mixed-ed"));
        let place = Offline {
            anime_id: at.anime_id,
            episode: at.episode,
            position: at.position,
            duration: at.duration,
            played: self.place.played + at.played,
            ending: ending.map_or(0., |s| s.start),
            at: now,
        };
        Self { place, unsent: true }
    }

    pub fn finished_online(&self, at: &At, now: i64) -> Self {
        let (anime_id, episode, duration) = (at.anime_id, at.episode, at.duration);
        let played = self.place.played;
        let place = Offline { anime_id, episode, position: duration, duration, played, ending: 0., at: now };
        Self { place, unsent: self.unsent }
    }

    pub fn sent(&self, sent: &Offline) -> Self {
        let same = self.place.at == sent.at;
        let played = if same { 0. } else { (self.place.played - sent.played).max(0.) };
        Self { place: Offline { played, ..self.place.clone() }, unsent: self.unsent && !same }
    }
}

pub fn saved_gap(episode: i64, next: i64) -> Option<String> {
    (next != episode + 1).then(|| format!("Episode {} isn't saved here.", episode + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(number: i64) -> Episode {
        Episode { number, display: number, air_date: Some(number * 100), ..Episode::default() }
    }

    fn list(count: i64) -> Vec<Episode> {
        (1..=count).map(episode).collect()
    }

    fn season(id: i64, ordinal: i64) -> Season {
        Season { id, ordinal, romaji: format!("Show {id}"), status: Some("FINISHED".into()), ..Season::default() }
    }

    const LATE: i64 = 1_000_000_000;

    #[test]
    fn played_time_counts_steps_and_never_seeks() {
        let mut progress = Progress::new(1, 2, 100., 0);
        assert_eq!(progress.left(true), None);
        for at in [100.5, 101., 101.5] {
            progress.moved(at, 1400.);
        }
        progress.sought(600.);
        progress.moved(600.25, 1400.);
        progress.moved(700., 1400.);
        assert_eq!(progress.beat(true, 9_999), None);
        let at = progress.beat(true, 10_000).unwrap();
        assert_eq!((at.position, at.played, at.last, at.still), (700., 1.75, false, false));
        assert_eq!(progress.beat(true, 19_999), None);
        assert_eq!(progress.beat(false, 20_000), None);
        assert!(progress.beat(true, 57_000).is_some());
        assert_eq!(progress.beat(true, 59_999), None);
        assert!(progress.beat(true, 60_000).is_some());
    }

    #[test]
    fn leaving_an_untouched_episode_is_still() {
        let mut progress = Progress::new(1, 2, 100., 0);
        progress.moved(100.4, 1400.);
        let at = progress.left(true).unwrap();
        assert!(at.last && at.still);
    }

    #[test]
    fn a_seek_while_paused_is_kept() {
        let mut progress = Progress::new(1, 2, 100., 0);
        progress.rests(100., 1400.);
        assert!(progress.left(true).unwrap().still);
        let mut progress = Progress::new(1, 2, 100., 0);
        progress.sought(600.);
        progress.rests(600., 1400.);
        let at = progress.left(true).unwrap();
        assert_eq!((at.position, at.played, at.still), (600., 0., false));
    }

    #[test]
    fn the_end_is_told_once() {
        let mut progress = Progress::new(1, 2, 0., 0);
        progress.moved(1.5, 1400.);
        let at = progress.ended().unwrap();
        assert_eq!((at.position, at.last, at.paused, at.still), (1400., true, true, false));
        assert_eq!(progress.left(true), None);
        progress.changed(false);
        assert!(progress.left(true).is_some());
    }

    #[test]
    fn filler_is_passed_over_when_choosing_the_next_one() {
        let mut episodes = list(4);
        episodes[1].filler = "filler".into();
        episodes[2].recap = true;
        let mut show = Show { id: 7, episode: 1, total: 4, episodes: &episodes, ..Show::default() };
        assert_eq!(Ahead::new(&show, LATE).goal(), Some(Pick { anime_id: 7, episode: 2 }));
        show.skip_filler = true;
        assert_eq!(Ahead::new(&show, LATE).goal(), Some(Pick { anime_id: 7, episode: 4 }));
        episodes[3].filler = "filler".into();
        let show = Show { id: 7, episode: 1, total: 4, episodes: &episodes, skip_filler: true, ..Show::default() };
        let ahead = Ahead::new(&show, LATE);
        assert_eq!(ahead.follows, Follows::Finale(None));
        assert_eq!(ahead.over(None).unwrap().title, "Only filler is left.");
        assert_eq!(ahead.small_over(None).as_deref(), Some("You finished it"));
    }

    #[test]
    fn the_small_player_says_how_it_ended() {
        let run = [Pick { anime_id: 7, episode: 1 }];
        let episodes = list(2);
        let mut show = Show { id: 7, episode: 1, total: 2, episodes: &episodes, ..Show::default() };
        let ahead = Ahead::new(&show, LATE);
        assert_eq!((ahead.small_over(None), ahead.asks(&run), ahead.asks(&[])), (None, true, false));
        show.episode = 2;
        let mut seasons = vec![season(7, 1), season(8, 2)];
        let ahead = Ahead::new(&show, LATE);
        assert_eq!((ahead.small_over(None).as_deref(), ahead.asks(&run)), (Some("You watched all 2 episodes"), false));
        assert_eq!(ahead.no_next(None).as_deref(), Some("This is the last episode"));
        assert!(!ahead.over(None).unwrap().alerted);
        seasons[1].status = Some("NOT_YET_RELEASED".into());
        seasons[1].alerts = true;
        show.seasons = &seasons;
        let ahead = Ahead::new(&show, LATE);
        assert_eq!(ahead.over(None).map(|over| (over.alert, over.alerted)), Some((Some(8), true)));
        assert_eq!(
            (small_asked(1), small_asked(3)),
            ("Paused after 1 episode".into(), "Paused after 3 episodes".into())
        );
    }

    #[test]
    fn a_finale_leads_to_the_season_after_the_last_seen_episode() {
        let episodes = list(2);
        let mut seasons = vec![season(7, 1), season(9, 3), season(8, 2)];
        seasons[2].progress = 4;
        seasons[2].episodes = Some(12);
        let show = Show { id: 7, episode: 2, total: 2, episodes: &episodes, seasons: &seasons, ..Show::default() };
        let ahead = Ahead::new(&show, LATE);
        assert_eq!((ahead.goal(), ahead.needs_episodes_of), (Some(Pick { anime_id: 8, episode: 5 }), Some(8)));
        assert_eq!(ahead.button_words().as_deref(), Some("Next: Show 8 · Ep 5"));
    }

    #[test]
    fn the_countdown_waits_for_the_score_and_starts_over() {
        let episodes = list(2);
        let habits = Habits { next_by_itself: true, ask_score: true, ..Habits::default() };
        let seasons = [season(7, 1), season(8, 2)];
        let show = Show { id: 7, episode: 2, total: 2, episodes: &episodes, seasons: &seasons, ..Show::default() };
        let ahead = Ahead::new(&show, LATE);
        let mut ended = Ended::new(&ahead, &habits, true, false, &Unattended::default(), LATE);
        let around = Around { auto_next: true, ..Around::default() };
        assert!(ended.rating);
        assert_eq!(ended.seconds_left(&ahead, &around, LATE), None);
        ended.rating = false;
        assert_eq!(ended.seconds_left(&ahead, &around, LATE + 3000), Some(5));
        assert_eq!(ended.seconds_left(&ahead, &around, LATE + 5999), Some(3));
        assert_eq!(ended.seconds_left(&ahead, &Around { window_open: true, ..around }, LATE + 6000), None);
        assert_eq!(ended.seconds_left(&ahead, &around, LATE + 7000), Some(5));
        assert_eq!(ended.seconds_left(&ahead, &around, LATE + 12_000), Some(0));
    }

    #[test]
    fn three_starts_alone_ask_if_anyone_is_there() {
        let episodes = list(9);
        let show = Show { id: 7, episode: 4, total: 9, episodes: &episodes, ..Show::default() };
        let ahead = Ahead::new(&show, LATE);
        let (mut alone, mut sleep) = (Unattended::default(), Sleep::Fired);
        for episode in 2..=4 {
            assert!(go_next(By::Countdown, &Pick { anime_id: 7, episode }, false, &mut sleep, &mut alone));
        }
        assert!(sleep.fired());
        let habits = Habits { still_watching: 3, ..Habits::default() };
        let ended = Ended::new(&ahead, &habits, true, true, &alone, LATE);
        assert!(ended.asks_if_watching(&ahead));
        let asked = ahead.still_watching(&ended.asked);
        assert_eq!(asked.line, "Paused after 3 episodes in a row with no one touching anything.");
        assert_eq!(asked.unmark.as_deref(), Some("Didn't see them? Unmark episodes 2–4"));
        assert!(!go_next(By::Key, &Pick::default(), false, &mut sleep, &mut alone));
        assert!(alone.run().is_empty() && !sleep.fired());
    }

    #[test]
    fn the_sleep_timer_fires_once() {
        let mut sleep = Sleep::after(15, 0);
        assert_eq!(sleep.words(0), "15 min left");
        assert_eq!(sleep.minutes_left(899_000), Some(1));
        assert!(!sleep.fires(899_999) && sleep.fires(900_000) && !sleep.fires(900_001));
        sleep.woken();
        assert_eq!(sleep, Sleep::Off);
        let mut sleep = Sleep::EndOfEpisode;
        sleep.episode_ended();
        assert!(sleep.fired());
    }

    #[test]
    fn a_stuck_picture_is_reopened_twice_a_minute_apart() {
        let mut dog = Watchdog::new(0);
        let seen = |position: f64| Seen { position, running: true, ..Seen::default() };
        assert!(!dog.stuck(&seen(5.), 0) && !dog.stuck(&seen(6.), 1000));
        assert!(!dog.stuck(&seen(6.), 15_999) && dog.stuck(&seen(6.), 16_000));
        assert!(!dog.stuck(&Seen { arriving: true, ..seen(6.) }, 16_000));
        assert!(!dog.stuck(&Seen { seeking: true, ..seen(6.) }, 45_999));
        dog.reopened(16_000);
        assert!(!dog.stuck(&seen(6.), 75_999) && dog.stuck(&seen(6.), 76_000));
        dog.reopened(76_000);
        assert!(!dog.stuck(&seen(6.), 900_000));
    }

    #[test]
    fn waiting_is_told_in_words() {
        let stage = Stage { step: Step::Data, peers: 1, bytes: 9, ..Stage::default() };
        let told = Starting::finding(&stage, false, 3, "9 B", 65);
        assert_eq!(
            told.words,
            "Connected to 1 person sharing this release, 9 B so far. This usually takes a few seconds."
        );
        assert_eq!((told.step, told.clock.as_deref()), (1, Some("1:05")));
        let told = Starting::finding(&Stage::default(), false, 3, "", 60);
        assert_eq!(told.stuck.as_deref(), Some("Still searching for Episode 3"));
        assert_eq!(buffering_words(false, None, "", 12), None);
        assert_eq!(buffering_words(false, None, "", 13).as_deref(), Some("Buffering…"));
    }

    #[test]
    fn playing_goes_on_after_a_reopen_unless_told_to_stop() {
        assert!(resumes(true, None, false, Sleep::Off) && resumes(true, Some(true), true, Sleep::Fired));
        assert!(!resumes(true, Some(false), false, Sleep::Off) && !resumes(true, None, false, Sleep::Fired));
        assert!(!resumes(false, None, false, Sleep::Off));
        assert_eq!((open_again(1), open_again(2)), (Some(OPEN_AGAIN), None));
        assert_eq!((read_again(true), read_again(false)), (Some(READ_AGAIN), None));
        assert!(!Sleep::Fired.holds_start(false, &Unattended::default()));
        assert!(Sleep::Fired.holds_start(true, &Unattended::default()));
    }

    #[test]
    fn asking_again_stops_when_everything_is_here() {
        let loaded = Loaded { complete: true, ranges: Vec::new() };
        assert!(loaded_again(Some(&loaded), false).is_none() && has_arrived(&loaded, 5.));
        let loaded = Loaded { complete: false, ranges: vec![(10., 20.)] };
        assert!(has_arrived(&loaded, 9.5) && !has_arrived(&loaded, 15.1) && !has_arrived(&loaded, 9.4));
        assert_eq!(loaded_again(Some(&loaded), true), Some(Duration::from_secs(12)));
        let sheet = |ready, partial, working| Sheet { interval: 10., ready, partial, working, ..Sheet::default() };
        let (new, old) = (Duration::from_secs(19), Duration::from_secs(20));
        assert_eq!(previews_again(&sheet(true, false, true), new), None);
        assert_eq!(previews_again(&sheet(false, false, false), new), Some(Duration::from_millis(1500)));
        assert_eq!(previews_again(&sheet(false, false, false), old), Some(Duration::from_secs(15)));
        assert_eq!(previews_again(&sheet(true, true, true), old), Some(Duration::from_millis(1500)));
        assert_eq!(previews_again(&Sheet::default(), new), None);
    }

    #[test]
    fn a_place_that_was_not_saved_is_told_only_when_the_pc_is_at_fault() {
        let mut fault = Fault { status: 502, ..Fault::stopped() };
        assert_eq!(place_not_saved(&fault), None);
        fault.details.error = "no".into();
        let words = "Couldn't save your place in this episode. Check the free space on the PC.";
        assert_eq!(place_not_saved(&fault).as_deref(), Some(words));
        fault.details.full_drive = "Drive D is full".into();
        let words = "Couldn't save your place in this episode. Drive D is full.";
        assert_eq!(place_not_saved(&fault).as_deref(), Some(words));
        assert_eq!(saved_gap(3, 4), None);
        assert_eq!(saved_gap(3, 6).as_deref(), Some("Episode 4 isn't saved here."));
        assert_eq!((resume_from(9., Some(0.), false), resume_from(9., Some(5.), true)), (9., 9.));
        assert_eq!(resume_from(9., Some(5.), false), 5.);
    }

    #[test]
    fn pictures_get_a_safe_name() {
        let name = screenshot_name("Re:Zero  <2>", "Episode 1 · What?\n", 725.9);
        assert_eq!(name, "Re Zero 2 - Episode 1 · What - 12m05s.png");
        assert_eq!(screenshot_name(&"é".repeat(200), "", 0.), format!("{}.png", "é".repeat(150)));
    }

    #[test]
    fn the_newer_place_wins_for_a_saved_copy() {
        let copy = SavedCopy { start_at: 30., saved_at: 100, watched_at: "0.9", skips: &[] };
        let kept = Offline { position: 200., duration: 1000., at: 500, ..Offline::default() };
        let there = SavedPlace { position: Some(700.), ago: 1000 };
        assert_eq!(copy.resume(None, None, 0), 30.);
        assert_eq!(copy.resume(Some(&kept), Some(&there), 1400), 200.);
        assert_eq!(copy.resume(Some(&kept), Some(&there), 1600), 700.);
        assert_eq!(copy.resume(Some(&kept), Some(&SavedPlace::default()), 1600), 200.);
        assert_eq!(copy.resume(Some(&Offline { position: 950., ..kept }), None, 0), 0.);
    }

    #[test]
    fn time_already_sent_is_not_counted_again() {
        let at = At { played: 10., ..At::default() };
        let first = Kept::default().add(&at, &[], 1);
        let second = first.add(&at, &[], 2);
        assert_eq!(second.place.played, 20.);
        let sent = second.sent(&first.place);
        assert_eq!((sent.place.played, sent.unsent), (10., true));
        assert_eq!((first.sent(&first.place).place.played, first.sent(&first.place).unsent), (0., false));
        let done = second.finished_online(&At { position: 950., duration: 1000., played: 5., ..At::default() }, 3);
        assert_eq!((done.place.position, done.place.played, done.place.at, done.unsent), (1000., 20., 3, true));
    }
}
