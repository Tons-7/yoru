use std::cmp::Reverse;

use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use super::library::{aired_of, count_of, grouped, tenths, time_left};
use crate::server::browse::{Card, SeasonName};
use crate::server::library::{Month, Stats, Taste, WatchTime, Watched};
use crate::server::schedule::{Aired, Day, Week};
use crate::server::shows::ListStatus;

const DAY: i64 = 86_400;
const DAY_MILLIS: i64 = DAY * 1000;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const SEASONS: [&str; 4] = ["WINTER", "SPRING", "SUMMER", "FALL"];
const UNDATED: i64 = i64::MAX;

#[derive(Clone, Debug)]
pub struct Clock {
    pub now_millis: i64,
    pub zone: TimeZone,
    pub hour24: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StartDate {
    pub year: i64,
    pub month: i64,
    pub day: i64,
}

fn weekday(date: Date) -> &'static str {
    WEEKDAYS[date.weekday().to_monday_zero_offset() as usize]
}

fn month(date: Date) -> &'static str {
    MONTHS[(date.month() - 1) as usize]
}

fn month_day(date: Date) -> String {
    format!("{} {}", &month(date)[..3], date.day())
}

fn month_year(date: Date) -> String {
    format!("{} {}", &month(date)[..3], date.year())
}

pub fn month_name(date: Date) -> String {
    format!("{} {}", month(date), date.year())
}

fn days_between(from: Date, to: Date) -> i64 {
    from.duration_until(to).as_secs() / DAY
}

fn rolled(year: i64, month: i64, day: i64) -> Option<Date> {
    let year = i16::try_from(year + (month - 1).div_euclid(12)).ok()?;
    let month = i8::try_from((month - 1).rem_euclid(12) + 1).ok()?;
    Date::new(year, month, 1).ok()?.checked_add((day - 1).days()).ok()
}

impl StartDate {
    pub fn read(text: &str) -> Self {
        let mut parts = text.split('-');
        let mut part = |size: usize| match parts.next() {
            None => Some(0),
            Some(word) if word.len() == size && word.bytes().all(|b| b.is_ascii_digit()) => word.parse().ok(),
            Some(_) => None,
        };
        let (Some(year), Some(month), Some(day)) = (part(4), part(2), part(2)) else { return Self::default() };
        if parts.next().is_some() { Self::default() } else { Self { year, month, day } }
    }

    fn order(self) -> i64 {
        let or = |n: i64, other: i64| if n == 0 { other } else { n };
        if self.year == 0 { UNDATED } else { self.year * 10_000 + or(self.month, 13) * 100 + or(self.day, 32) }
    }
}

impl Clock {
    pub fn now(&self) -> i64 {
        self.now_millis.div_euclid(1000)
    }

    fn local(&self, unix: i64) -> DateTime {
        self.zone.to_datetime(Timestamp::from_second(unix).unwrap_or(Timestamp::UNIX_EPOCH))
    }

    pub fn date(&self, unix: i64) -> Date {
        self.local(unix).date()
    }

    pub fn today(&self) -> Date {
        self.date(self.now())
    }

    pub fn midnight(&self, date: Date) -> i64 {
        self.zone.to_timestamp(date.at(0, 0, 0, 0)).map_or(0, |at| at.as_second())
    }

    fn days_ahead(&self, unix: i64) -> i64 {
        days_between(self.today(), self.date(unix))
    }

    fn millis_ahead(&self, unix: i64) -> i64 {
        unix.saturating_mul(1000).saturating_sub(self.now_millis)
    }

    fn within_a_day(&self, unix: i64) -> bool {
        self.millis_ahead(unix).saturating_abs() < DAY_MILLIS
    }

    pub fn time(&self, unix: i64) -> String {
        let at = self.local(unix);
        let (hour, minute) = (at.hour(), at.minute());
        if self.hour24 {
            return format!("{hour:02}:{minute:02}");
        }
        let half = if hour < 12 { "AM" } else { "PM" };
        format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
    }

    pub fn relative(&self, unix: i64) -> String {
        let ahead = self.millis_ahead(unix);
        let minutes = (ahead.saturating_abs().saturating_add(30_000) / 60_000).max(1);
        let text = if minutes < 60 {
            format!("{minutes}m")
        } else if self.within_a_day(unix) {
            format!("{}h", ((minutes + 30) / 60).min(23))
        } else {
            format!("{}d", self.days_ahead(unix).abs().max(1))
        };
        if ahead >= 0 { format!("in {text}") } else { format!("{text} ago") }
    }

    fn just_now(&self, unix: i64) -> bool {
        self.millis_ahead(unix) > -60_000
    }

    pub fn since(&self, unix: i64) -> String {
        if self.just_now(unix) { "just now".into() } else { self.relative(unix) }
    }

    pub fn day(&self, unix: i64) -> String {
        match self.days_ahead(unix) {
            0 => "Today".into(),
            1 => "Tomorrow".into(),
            -1 => "Yesterday".into(),
            -6..=6 => weekday(self.date(unix))[..3].into(),
            _ => month_day(self.date(unix)),
        }
    }

    pub fn when(&self, unix: i64) -> String {
        if self.within_a_day(unix) { self.relative(unix) } else { self.day(unix) }
    }

    pub fn when_past(&self, unix: i64) -> String {
        if self.just_now(unix) { "just now".into() } else { self.when(unix) }
    }

    pub fn moment(&self, date: Date, minute: i64) -> i64 {
        let (hour, minute) = ((minute / 60) as i8, (minute % 60) as i8);
        self.zone.to_timestamp(date.at(hour, minute, 0, 0)).map_or(0, |at| at.as_second())
    }

    pub fn minute(&self, unix: i64) -> i64 {
        let at = self.local(unix);
        i64::from(at.hour()) * 60 + i64::from(at.minute())
    }

    pub fn planned_day(&self, date: Date) -> String {
        format!("{}, {}", weekday(date), month_day(date))
    }

    pub fn planned_on(&self, unix: i64) -> String {
        let on = if self.days_ahead(unix) > 1 { "on " } else { "" };
        format!("{on}{}", self.planned(unix))
    }

    pub fn planned(&self, unix: i64) -> String {
        let day = match self.days_ahead(unix) {
            0 => "today".into(),
            1 => "tomorrow".into(),
            _ => {
                let date = self.date(unix);
                format!("{}, {}", &weekday(date)[..3], month_day(date))
            }
        };
        format!("{day} at {}", self.time(unix))
    }

    pub fn day_and_time(&self, unix: i64) -> String {
        format!("{} {}", self.day(unix), self.time(unix))
    }

    pub fn day_and_time_inside(&self, unix: i64) -> String {
        let words = self.day_and_time(unix);
        if self.days_ahead(unix).abs() > 1 { words } else { words[..1].to_lowercase() + &words[1..] }
    }

    pub fn countdown(&self, unix: i64) -> Option<String> {
        self.within_a_day(unix).then(|| self.relative(unix))
    }

    pub fn out_day(&self, unix: i64) -> String {
        if self.millis_ahead(unix) <= 0 {
            return "soon".into();
        }
        match self.days_ahead(unix) {
            ..=0 => "today".into(),
            1 => "tomorrow".into(),
            2..=6 => weekday(self.date(unix))[..3].into(),
            _ => month_day(self.date(unix)),
        }
    }

    pub fn last_watched(&self, unix: i64) -> Option<String> {
        if unix == 0 {
            return None;
        }
        let date = self.date(unix);
        Some(match -self.days_ahead(unix) {
            ..=0 => "Today".into(),
            1 => "Yesterday".into(),
            back @ 2..=6 => format!("{back} days ago"),
            _ if date.year() == self.today().year() => month_day(date),
            _ => month_year(date),
        })
    }

    pub fn day_heading(&self, unix: i64) -> String {
        let date = self.date(unix);
        match -self.days_ahead(unix) {
            ..=0 => "Today".into(),
            1 => "Yesterday".into(),
            _ => format!("{}, {}", weekday(date), month_day(date)),
        }
    }

    pub fn starts(&self, date: &str) -> Option<String> {
        let StartDate { year, month, day } = StartDate::read(date);
        if year == 0 {
            return None;
        }
        let over = match (month, day) {
            (month, 1..) => rolled(year, month, day + 1),
            (0, _) => rolled(year, 13, 1),
            (month, _) => rolled(year, month + 1, 1),
        }?;
        let word = if self.millis_ahead(self.midnight(over)) <= 0 { "Was due" } else { "Starts" };
        if month == 0 {
            return Some(format!("{word} {year}"));
        }
        let when = rolled(year, month, day.max(1))?;
        let near = self.millis_ahead(self.midnight(when)).abs() < 330 * DAY_MILLIS;
        Some(format!("{word} {}", if day > 0 && near { month_day(when) } else { month_year(when) }))
    }

    pub fn start_of(&self, card: &Card) -> StartDate {
        if card.next_episode != 1 || card.next_airing_at == 0 {
            return StartDate::read(&card.start_date);
        }
        let date = self.date(card.next_airing_at);
        StartDate { year: date.year().into(), month: date.month().into(), day: date.day().into() }
    }

    pub fn season(&self) -> SeasonName {
        let today = self.today();
        SeasonName { season: SEASONS[(today.month() as usize - 1) / 3].into(), year: today.year().into() }
    }

    pub fn next_season(&self) -> SeasonName {
        let today = self.today();
        let next = (today.month() as usize - 1) / 3 + 1;
        SeasonName { season: SEASONS[next % 4].into(), year: i64::from(today.year()) + (next / 4) as i64 }
    }

    fn week(&self, days: i64, start: i64, mine: bool) -> Week {
        let now = Timestamp::from_second(self.now()).unwrap_or(Timestamp::UNIX_EPOCH);
        Week {
            days,
            minutes_east: (self.zone.to_offset(now).seconds() / 60).into(),
            zone: self.zone.iana_name().unwrap_or_default().into(),
            start,
            mine,
        }
    }

    pub fn ask_today(&self) -> Week {
        self.week(1, 0, false)
    }

    pub fn ask_coming(&self, mine: bool) -> Week {
        self.week(8, self.now() - DAY, mine)
    }

    pub fn ask_aired(&self, hours: i64) -> Week {
        let first = self.date(self.now() - hours * 3600);
        self.week((days_between(first, self.today()) + 1).min(28), self.midnight(first), false)
    }
}

pub fn soonest_first<'a>(cards: &'a [Card], clock: &Clock) -> Vec<&'a Card> {
    let mut sorted: Vec<_> = cards.iter().collect();
    sorted.sort_by_cached_key(|card| clock.start_of(card).order());
    sorted
}

pub const START_GROUPS: [&str; 3] = ["This month", "Next month", "Later"];
pub const ALREADY_OUT: &str = "Already out or cancelled";

pub fn start_group(card: &Card, clock: &Clock) -> &'static str {
    let start = clock.start_of(card);
    let today = clock.today();
    let ahead = (start.year - i64::from(today.year())) * 12 + start.month - i64::from(today.month());
    match ahead {
        _ if start.year == 0 || start.month == 0 => "Later",
        0 => "This month",
        1 => "Next month",
        _ => "Later",
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Range {
    Day,
    #[default]
    ThreeDays,
    Week,
}

impl Range {
    pub const ALL: [Self; 3] = [Self::Day, Self::ThreeDays, Self::Week];

    pub fn hours(self) -> i64 {
        match self {
            Self::Day => 24,
            Self::ThreeDays => 72,
            Self::Week => 168,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Last day",
            Self::ThreeDays => "3 days",
            Self::Week => "Week",
        }
    }

    pub fn wider(self) -> Option<(Self, &'static str)> {
        match self {
            Self::Day => Some((Self::ThreeDays, "Look back 3 days")),
            Self::ThreeDays => Some((Self::Week, "Look back a week")),
            Self::Week => None,
        }
    }
}

pub fn out_now<'a>(items: &'a [Aired], hours: i64, clock: &Clock) -> Vec<&'a Aired> {
    let span = hours * 3_600_000;
    let mut aired: Vec<_> = items.iter().filter(|it| (-span..=0).contains(&clock.millis_ahead(it.airing_at))).collect();
    aired.sort_by_key(|it| Reverse(it.airing_at));
    aired
}

pub fn show_count<'a>(items: impl IntoIterator<Item = &'a Aired>) -> usize {
    let mut ids: Vec<_> = items.into_iter().map(|it| it.anime_id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.len()
}

pub fn out_now_tab(aired: &[&Aired]) -> String {
    match show_count(aired.iter().copied().filter(|it| it.on_list && !it.watched)) {
        0 => "Out now".into(),
        n => format!("Out now · {n}"),
    }
}

pub struct OutDay<'a> {
    pub heading: String,
    pub shows: Vec<ShowRelease<'a>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShowRelease<'a> {
    pub first: &'a Aired,
    pub newest: &'a Aired,
    pub episodes: Vec<&'a Aired>,
}

pub fn out_days<'a>(aired: &[&'a Aired], clock: &Clock) -> Vec<OutDay<'a>> {
    by_day(aired, |it| it.airing_at, clock)
        .into_iter()
        .map(|(heading, group)| OutDay { heading, shows: by_show(&group) })
        .collect()
}

pub fn my_list_line(aired: &[&Aired]) -> Option<String> {
    let all = show_count(aired.iter().copied());
    let mine = show_count(aired.iter().copied().filter(|it| it.on_list));
    (all > mine).then(|| format!("Your list · {mine} of {all} shows."))
}

pub fn by_show<'a>(items: &[&'a Aired]) -> Vec<ShowRelease<'a>> {
    grouped_by(items, |it| it.anime_id)
        .into_iter()
        .filter_map(|(_, mut episodes)| {
            episodes.sort_by_key(|it| it.episode);
            let newest = *episodes.last()?;
            let first = episodes.iter().copied().find(|it| !it.watched).unwrap_or(newest);
            Some(ShowRelease { first, newest, episodes })
        })
        .collect()
}

fn grouped_by<T: Copy, K: PartialEq>(items: &[T], key: impl Fn(T) -> K) -> Vec<(K, Vec<T>)> {
    let mut groups: Vec<(K, Vec<T>)> = Vec::new();
    for &item in items {
        let key = key(item);
        match groups.iter_mut().find(|(known, _)| *known == key) {
            Some((_, group)) => group.push(item),
            None => groups.push((key, vec![item])),
        }
    }
    groups
}

pub fn by_day<'a, T>(items: &[&'a T], at: impl Fn(&T) -> i64, clock: &Clock) -> Vec<(String, Vec<&'a T>)> {
    grouped_by(items, |item| clock.day_heading(at(item)))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Done,
    Ready,
    Wait,
    Late,
    Next,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    pub tone: Tone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseState {
    pub word: &'static str,
    pub tone: Tone,
    pub checked: Option<String>,
}

impl ReleaseState {
    pub fn text(&self) -> String {
        match &self.checked {
            Some(checked) => format!("{} · {checked}", self.word),
            None => self.word.into(),
        }
    }
}

pub fn release_state(item: &Aired, clock: &Clock) -> Option<ReleaseState> {
    let aired = item.airing_at <= clock.now();
    let state = |word, tone| Some(ReleaseState { word, tone, checked: None });
    if item.watched && aired {
        state("Watched", Tone::Done)
    } else if item.out {
        state("Ready to play", Tone::Ready)
    } else if !item.watch || !aired {
        None
    } else if item.no_sites {
        state("No release sites yet", Tone::Wait)
    } else {
        let checked = (item.checked_at != 0).then(|| format!("checked {}", clock.since(item.checked_at)));
        Some(ReleaseState { word: "Not found yet", tone: Tone::Wait, checked })
    }
}

pub fn left_of(item: &Aired) -> Option<String> {
    let started = item.position != 0. && item.duration != 0. && !item.watched;
    started.then(|| time_left(item.position, Some(item.duration)))
}

pub struct Slot<'a> {
    pub at: i64,
    pub items: Vec<&'a Aired>,
}

pub struct Coming<'a> {
    pub today: usize,
    pub shown: usize,
    pub day: Option<&'a Day>,
    pub next: Option<&'a Aired>,
    pub earlier: usize,
    pub slots: Vec<Slot<'a>>,
    pub now_line: bool,
    pub alerted: Vec<&'a Aired>,
}

pub fn same(item: &Aired, other: Option<&Aired>) -> bool {
    other.is_some_and(|other| std::ptr::eq(item, other))
}

pub fn coming<'a>(days: &'a [Day], picked: Option<&str>, clock: &Clock) -> Coming<'a> {
    let now = clock.now();
    let today = days.iter().position(|day| day.today).unwrap_or(0);
    let shown = picked.and_then(|date| days.iter().position(|day| day.date == date)).unwrap_or(today);
    let day = days.get(shown);
    let ahead: Vec<_> = days.iter().flat_map(|day| &day.items).filter(|it| it.airing_at > now).collect();
    let next = ahead.first().copied();
    let items = day.map_or(&[][..], |day| &day.items);
    let hide = |it: &Aired| day.is_some_and(|day| day.today) && it.airing_at <= now;
    let earlier = items.iter().filter(|it| hide(it)).count();
    let mut slots: Vec<Slot> = Vec::new();
    for item in items.iter().filter(|it| !hide(it)) {
        match slots.last_mut() {
            Some(slot) if slot.at == item.airing_at => slot.items.push(item),
            _ => slots.push(Slot { at: item.airing_at, items: vec![item] }),
        }
    }
    let now_line = earlier > 0 && slots.first().is_some_and(|slot| slot.items.first().is_some_and(|it| same(it, next)));
    let with_alert: Vec<_> = ahead.into_iter().filter(|it| it.alerts).collect();
    let alerted = grouped_by(&with_alert, |it| it.anime_id).into_iter().map(|(_, group)| group[0]).collect();
    Coming { today, shown, day, next, earlier, slots, now_line, alerted }
}

pub fn week_of(days: &[Day]) -> &[Day] {
    let today = days.iter().position(|day| day.today).unwrap_or(0);
    &days[today..days.len().min(today + 7)]
}

pub fn day_name(day: &Day, today: Option<&str>, short: bool) -> String {
    let read = |text: &str| text.parse::<Date>().ok();
    let ahead = today.and_then(read).zip(read(&day.date)).map(|(from, to)| days_between(from, to));
    match ahead {
        Some(0) => "Today".into(),
        _ if short => day.weekday.chars().take(3).collect(),
        Some(-1) => "Yesterday".into(),
        Some(1) => "Tomorrow".into(),
        _ => day.weekday.clone(),
    }
}

fn day_number(day: &Day) -> i64 {
    day.date.get(8..).and_then(|text| text.parse().ok()).unwrap_or(0)
}

pub fn day_short(day: &Day, today: Option<&str>) -> String {
    let name = day_name(day, today, true);
    if day.today || day.missing { name } else { format!("{name} {}", day_number(day)) }
}

pub fn day_date(date: &str) -> String {
    date.parse().map_or_else(|_| date.to_string(), month_day)
}

pub struct DayTab {
    pub name: String,
    pub date: String,
    pub detail: String,
    pub mine: bool,
    pub spoken: String,
}

pub fn day_tab(day: &Day, today: Option<&str>) -> DayTab {
    let name = day_name(day, today, false);
    let date = day_date(&day.date);
    let mine = day.items.iter().any(|it| it.on_list);
    let detail = if day.missing { date.clone() } else { format!("{date} · {}", day_eps(day)) };
    let spoken = format!(
        "{name}, {date}, {}{}",
        day_count(day, "couldn't load"),
        if mine { ", with shows from your list" } else { "" }
    );
    DayTab { name, date, detail, mine, spoken }
}

pub fn day_eps(day: &Day) -> String {
    match day.items.len() {
        0 => "Nothing".into(),
        1 => "1 ep".into(),
        count => format!("{count} eps"),
    }
}

fn day_count(day: &Day, missing: &str) -> String {
    if day.missing { missing.into() } else { count_of(day.items.len() as i64, "episode") }
}

pub struct WeekDay {
    pub heading: String,
    pub count: String,
    pub empty: Option<&'static str>,
    pub now_line: Option<usize>,
}

pub fn week_day(day: &Day, today: Option<&str>, mine: bool, clock: &Clock) -> WeekDay {
    let number = day_number(day);
    let short: String = day.weekday.chars().take(3).collect();
    let empty = match (day.items.is_empty(), day.missing, mine) {
        (false, ..) => None,
        (_, true, _) => Some("Couldn't load this day."),
        (_, _, true) => None,
        _ => Some("Nothing airs."),
    };
    let nothing_own = mine && day.items.is_empty() && !day.missing;
    let ahead = day.items.iter().position(|it| it.airing_at > clock.now()).unwrap_or(day.items.len());
    WeekDay {
        heading: if day.today {
            format!("{short} {number} · Today")
        } else {
            format!("{} {number}", day_name(day, today, true))
        },
        count: if nothing_own { "Nothing".into() } else { day_count(day, "Couldn't load") },
        empty,
        now_line: (day.today && !day.items.is_empty()).then_some(ahead),
    }
}

pub struct RowFacts {
    pub parts: Vec<Said>,
    pub all: String,
}

pub fn row_facts(item: &Aired, is_next: bool, weekday: &str, clock: &Clock) -> RowFacts {
    let said = |text: String, tone| Said { text, tone };
    let mut parts = vec![said(format!("Ep {}", item.episode), Tone::Plain)];
    let mut facts = Vec::new();
    if !item.watched && item.behind > 0 {
        facts.push(format!("{} behind", item.behind));
    } else if item.on_list && !item.watched && item.behind == 0 && item.airing_at > clock.now() {
        facts.push("On list".into());
    }
    if item.jst_weekday != weekday {
        facts.push(format!("{} in Japan", item.jst_weekday));
    }
    let delayed =
        (item.delayed_from != 0).then(|| format!("Delayed, was due {}", month_day(clock.date(item.delayed_from))));
    match (release_state(item, clock), delayed) {
        (Some(state), delayed) => {
            parts.push(said(state.text(), state.tone));
            facts.splice(0..0, delayed);
        }
        (None, Some(delayed)) => parts.push(said(delayed, Tone::Late)),
        (None, None) if is_next => parts.push(said("Next".into(), Tone::Next)),
        _ => {}
    }
    parts.extend(facts.first().map(|fact| said(fact.clone(), Tone::Plain)));
    RowFacts { parts, all: facts.join(", ") }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Watched,
    Play { ready: bool },
    Alert,
}

pub fn control(item: &Aired, clock: &Clock) -> Control {
    let aired = item.airing_at <= clock.now();
    match (aired, item.watched, item.out) {
        (true, true, _) => Control::Watched,
        (true, ..) | (_, _, true) => Control::Play { ready: item.out },
        _ => Control::Alert,
    }
}

pub fn airs_next_line(item: &Aired, clock: &Clock) -> String {
    format!("Ep {} · {} · {}", item.episode, clock.time(item.airing_at), clock.when(item.airing_at))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Following<'a> {
    Done,
    Waiting { episode: i64, at: Option<i64> },
    Play { episode: i64, resume: Option<&'a Watched> },
}

pub fn following<'a>(entries: &[&'a Watched], clock: &Clock) -> Following<'a> {
    let Some(show) = entries.first() else { return Following::Done };
    if show.list_status == Some(ListStatus::Completed) {
        return Following::Done;
    }
    let again = show.list_status == Some(ListStatus::Repeating);
    let played = entries.iter().filter(|e| e.finished && !again).map(|e| e.episode);
    let episode = played.fold(show.progress, i64::max) + 1;
    if show.episodes.is_some_and(|total| total != 0 && episode > total) {
        return Following::Done;
    }
    let now = clock.now();
    let aired = aired_of(show.episodes, show.next_episode, show.next_airing_at, show.airing.as_deref(), now);
    if aired.is_some_and(|aired| episode > aired) {
        return Following::Waiting { episode, at: show.next_airing_at.filter(|at| *at > now) };
    }
    let resume = entries.iter().copied().find(|e| e.episode == episode && !e.finished && e.position > 0.);
    Following::Play { episode, resume }
}

impl Following<'_> {
    pub fn text(&self, total: Option<i64>, clock: &Clock) -> String {
        match self {
            Self::Done => match total {
                Some(total) if total > 1 => format!("Done · {total} eps"),
                _ => "Done".into(),
            },
            Self::Waiting { episode, at: Some(at) } => {
                format!("Up next: Episode {episode} · out {}", clock.out_day(*at))
            }
            Self::Waiting { episode, at: None } => format!("Up next: Episode {episode} · not out yet"),
            Self::Play { episode, resume: None } => format!("Up next: Episode {episode}"),
            Self::Play { episode, resume: Some(entry) } => {
                format!("Up next: Episode {episode} · {}", time_left(entry.position, entry.duration))
            }
        }
    }
}

pub struct HistoryDay<'a> {
    pub heading: String,
    pub shows: Vec<HistoryShow<'a>>,
}

pub struct HistoryShow<'a> {
    pub latest: &'a Watched,
    pub episodes: Vec<&'a Watched>,
    pub following: Option<Following<'a>>,
}

pub fn history_days<'a>(entries: &[&'a Watched], clock: &Clock) -> Vec<HistoryDay<'a>> {
    let mut by_show = grouped_by(entries, |entry| entry.anime_id);
    let days = by_day(entries, |entry| entry.last_played, clock);
    let mut show = |(id, mut episodes): (i64, Vec<&'a Watched>)| {
        let whole = by_show.iter().position(|(known, _)| *known == id).map(|at| by_show.swap_remove(at).1);
        let latest = episodes[0];
        episodes.sort_by_key(|entry| Reverse(entry.episode));
        HistoryShow { latest, episodes, following: whole.map(|whole| following(&whole, clock)) }
    };
    days.into_iter()
        .map(|(heading, group)| HistoryDay {
            heading,
            shows: grouped_by(&group, |entry| entry.anime_id).into_iter().map(&mut show).collect(),
        })
        .collect()
}

pub struct HistoryRow {
    pub done: bool,
    pub on_list: bool,
    pub percent: f64,
    pub words: String,
    pub time: String,
    pub spoken: String,
}

pub fn history_row(entry: &Watched, clock: &Clock) -> HistoryRow {
    let on_list = entry.progress >= entry.episode;
    let counted = on_list || entry.list_status == Some(ListStatus::Repeating);
    let done = entry.finished || (entry.position == 0. && entry.play_count > 0 && counted);
    let times = entry.play_count;
    let words = match (done, entry.position == 0.) {
        (true, _) if times > 1 => format!("Watched · {times}×"),
        (true, _) => "Watched".into(),
        (_, true) => "Not marked watched".into(),
        _ => time_left(entry.position, entry.duration),
    };
    let time = clock.time(entry.last_played);
    let verb = if done || entry.position == 0. { "Play" } else { "Resume" };
    let state = if done && times > 1 { format!("watched {times} times") } else { words.to_lowercase() };
    let spoken = format!("{verb} episode {} of {}, {state}, last played at {time}", entry.episode, entry.title);
    let percent = if done { 100. } else { entry.percent.clamp(0., 100.) };
    HistoryRow { done, on_list, percent, words, time, spoken }
}

pub fn hours(seconds: f64) -> String {
    let hours = seconds / 3600.;
    if hours >= 10. {
        format!("{} h", grouped(hours.round() as i64))
    } else if hours >= 1. {
        format!("{} h", tenths(hours))
    } else {
        format!("{} min", (seconds / 60.).round())
    }
}

fn plain_hours(seconds: f64) -> String {
    hours(seconds).replace(',', "")
}

fn bar(seconds: f64, most: f64, least: f64) -> f64 {
    (seconds / most.max(1.) * 100.).max(least)
}

pub fn watch_time_tiles(told: &WatchTime) -> [(&'static str, String); 5] {
    [
        ("Last 7 days", plain_hours(told.week_seconds)),
        ("Last 30 days", plain_hours(told.month_seconds)),
        ("All time", plain_hours(told.total_seconds)),
        ("Episodes finished", told.episodes.to_string()),
        ("Shows completed", told.completed.to_string()),
    ]
}

pub struct Bar {
    pub label: String,
    pub text: String,
    pub height: f64,
    pub empty: bool,
}

pub fn day_bars(told: &WatchTime) -> Vec<Bar> {
    let most = told.days.iter().map(|day| day.seconds).fold(0., f64::max);
    let bar = |day: &crate::server::library::Day| {
        let label = day_date(&day.day);
        let text = format!("{label}: {}", plain_hours(day.seconds));
        Bar { label, text, height: bar(day.seconds, most, 8.), empty: day.seconds == 0. }
    };
    told.days.iter().map(bar).collect()
}

pub fn last_day_label(told: &WatchTime, clock: &Clock) -> String {
    let Some(last) = told.days.last() else { return String::new() };
    let date = day_date(&last.day);
    if date == month_day(clock.today()) { "Today".into() } else { date }
}

pub fn stats_empty(told: &Stats) -> bool {
    told.total_seconds == 0. && told.shows == 0
}

pub fn stats_tiles(told: &Stats) -> [(&'static str, String); 4] {
    [
        ("Time watched", hours(told.total_seconds)),
        ("Episodes finished", grouped(told.episodes)),
        ("Shows completed", grouped(told.completed)),
        ("Shows watched", grouped(told.shows)),
    ]
}

fn month_date(text: &str) -> Option<Date> {
    let (year, month) = text.split_once('-')?;
    rolled(year.parse().ok()?, month.parse().ok().filter(|month| (0..=99).contains(month))?, 1)
}

fn long_month(text: &str) -> String {
    month_date(text).map_or_else(|| text.to_string(), |date| format!("{} {}", month(date), date.year()))
}

pub fn month_bars(months: &[Month]) -> Vec<Bar> {
    let most = months.iter().map(|month| month.seconds).fold(0., f64::max);
    let bar = |told: &Month| Bar {
        label: month_date(&told.month).map_or_else(|| told.month.clone(), |date| month(date)[..3].into()),
        text: format!("{}: {}", long_month(&told.month), hours(told.seconds)),
        height: bar(told.seconds, most, 4.),
        empty: told.seconds == 0.,
    };
    months.iter().map(bar).collect()
}

pub fn months_line(months: &[Month]) -> String {
    let now = months.last();
    let this = format!("This month {}", hours(now.map_or(0., |month| month.seconds)));
    let most = months.iter().rev().max_by(|a, b| a.seconds.total_cmp(&b.seconds));
    match most {
        Some(most) if most.seconds > 0. && Some(&most.month) != now.map(|month| &month.month) => {
            format!("{this} · most in {}, {}", long_month(&most.month), hours(most.seconds))
        }
        _ => this,
    }
}

pub fn season_name(name: &str) -> String {
    let mut words = name.split(' ');
    let season = words.next().unwrap_or_default();
    let season = match season {
        "WINTER" => "Winter",
        "SPRING" => "Spring",
        "SUMMER" => "Summer",
        "FALL" => "Fall",
        other => other,
    };
    format!("{season} {}", words.next().unwrap_or_default()).trim().into()
}

pub fn ranked(items: &[Taste]) -> Vec<Bar> {
    let most = items.first().map_or(0., |first| first.seconds);
    let bar = |taste: &Taste| Bar {
        label: taste.name.clone(),
        text: format!(
            "{} · {}",
            hours(taste.seconds),
            if taste.shows == 1 { "1 show".into() } else { format!("{} shows", taste.shows) }
        ),
        height: bar(taste.seconds, most, 3.),
        empty: taste.seconds == 0.,
    };
    items.iter().map(bar).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock(now: &str, zone: &str) -> Clock {
        let now = now.parse::<Timestamp>().unwrap();
        Clock { now_millis: now.as_millisecond(), zone: TimeZone::get(zone).unwrap(), hour24: false }
    }

    fn at(time: &str) -> i64 {
        time.parse::<Timestamp>().unwrap().as_second()
    }

    fn aired(id: i64, episode: i64, airing_at: i64) -> Aired {
        Aired { anime_id: id, episode, airing_at, ..Aired::default() }
    }

    #[test]
    fn days_follow_the_calendar_not_the_hours() {
        let clock = clock("2026-12-29T22:30:00Z", "Asia/Tokyo");
        assert_eq!(clock.day(at("2026-12-29T14:59:00Z")), "Yesterday");
        assert_eq!(clock.day(at("2026-12-29T15:00:00Z")), "Today");
        assert_eq!(clock.day_and_time(at("2026-12-30T15:05:00Z")), "Tomorrow 12:05 AM");
        assert_eq!(clock.day_and_time_inside(at("2026-12-30T15:05:00Z")), "tomorrow 12:05 AM");
        assert_eq!(clock.day_and_time_inside(at("2027-01-01T15:05:00Z")), "Sat 12:05 AM");
        assert_eq!(clock.when(at("2026-12-30T15:05:00Z")), "in 17h");
        assert_eq!(clock.out_day(at("2027-01-20T15:05:00Z")), "Jan 21");
        assert_eq!(clock.day_heading(at("2026-12-01T00:00:00Z")), "Tuesday, Dec 1");
    }

    #[test]
    fn a_day_without_a_midnight_still_starts() {
        let clock = clock("2026-03-29T10:00:00Z", "Asia/Beirut");
        assert_eq!(clock.midnight(clock.today()), at("2026-03-28T22:00:00Z"));
        assert_eq!(clock.day(at("2026-03-28T21:59:00Z")), "Yesterday");
        assert_eq!(clock.day(at("2026-03-30T20:59:00Z")), "Tomorrow");
    }

    #[test]
    fn two_fridays_in_the_strip_are_told_apart() {
        let day = |date: &str, weekday: &str, today: bool| Day {
            date: date.into(),
            weekday: weekday.into(),
            today,
            ..Day::default()
        };
        let short = |day: Day| day_short(&day, Some("2027-01-02"));
        assert_eq!(short(day("2027-01-01", "Friday", false)), "Fri 1");
        assert_eq!(short(day("2027-01-08", "Friday", false)), "Fri 8");
        assert_eq!(short(day("2027-01-02", "Saturday", true)), "Today");
    }

    #[test]
    fn a_short_day_still_asks_for_today() {
        let week = clock("2026-03-29T21:30:00Z", "Asia/Beirut").ask_aired(48);
        assert_eq!((week.start, week.days), (at("2026-03-26T22:00:00Z"), 4));
        let week = clock("2026-12-29T10:00:00Z", "Asia/Beirut").ask_aired(48);
        assert_eq!((week.start, week.days), (at("2026-12-26T22:00:00Z"), 3));
    }

    #[test]
    fn hours_can_be_24() {
        let mut clock = clock("2026-12-29T00:00:00Z", "UTC");
        assert_eq!(clock.time(at("2026-12-29T00:05:00Z")), "12:05 AM");
        clock.hour24 = true;
        assert_eq!(clock.time(at("2026-12-29T00:05:00Z")), "00:05");
        assert_eq!(clock.time(at("2026-12-29T21:05:00Z")), "21:05");
    }

    #[test]
    fn start_dates_may_miss_parts() {
        let clock = clock("2026-12-29T12:00:00Z", "UTC");
        assert_eq!(clock.starts("2027-01-04").unwrap(), "Starts Jan 4");
        assert_eq!(clock.starts("2027-04").unwrap(), "Starts Apr 2027");
        assert_eq!(clock.starts("2027").unwrap(), "Starts 2027");
        assert_eq!(clock.starts("2026-12-28").unwrap(), "Was due Dec 28");
        assert_eq!(clock.starts("soon"), None);
    }

    #[test]
    fn earlier_today_is_folded_and_the_line_sits_before_the_next() {
        let clock = clock("2026-12-29T12:00:00Z", "UTC");
        let now = clock.now();
        let items = vec![aired(1, 1, now - 60), aired(2, 1, now + 60), aired(3, 1, now + 60), aired(4, 1, now + 90)];
        let days = [Day { date: "2026-12-29".into(), today: true, items, ..Day::default() }];
        let told = coming(&days, None, &clock);
        assert_eq!((told.earlier, told.slots.len(), told.slots[0].items.len()), (1, 2, 2));
        assert!(told.now_line && same(&days[0].items[1], told.next));
    }

    #[test]
    fn a_show_plays_its_first_unwatched_episode() {
        let mut items = [aired(1, 3, 30), aired(1, 1, 10), aired(1, 2, 20)];
        items[1].watched = true;
        let shows = by_show(&items.iter().collect::<Vec<_>>());
        assert_eq!((shows[0].first.episode, shows[0].newest.episode), (2, 3));
    }

    #[test]
    fn a_rewatch_counts_from_the_list_not_from_what_was_played() {
        let clock = clock("2026-12-29T12:00:00Z", "UTC");
        let mut entry = Watched { episode: 9, finished: true, progress: 2, episodes: Some(12), ..Watched::default() };
        assert_eq!(following(&[&entry], &clock).text(Some(12), &clock), "Up next: Episode 10");
        entry.list_status = Some(ListStatus::Repeating);
        assert_eq!(following(&[&entry], &clock).text(Some(12), &clock), "Up next: Episode 3");
    }

    #[test]
    fn watch_time_reads_in_hours_or_minutes() {
        assert_eq!(hours(3_599.), "60 min");
        assert_eq!(hours(5_400.), "1.5 h");
        assert_eq!(hours(5_400_000.), "1,500 h");
        assert_eq!(plain_hours(5_400_000.), "1500 h");
    }
}
