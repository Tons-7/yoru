use std::collections::HashMap;
use std::time::Duration;

use super::library::{clock_time, count_of, episode_count, episode_span, format_name, is_film, tenths, time_left};
use super::schedule::{Clock, ReleaseState, Tone, left_of, out_now, release_state, soonest_first};
use super::search::Query;
use crate::server::browse::{Card, SeasonName};
use crate::server::library::{Next, Shelved};
use crate::server::schedule::{Aired, Day};
use crate::server::shows::ListStatus;

pub const SLIDE_TIME: Duration = Duration::from_secs(9);
pub const RELEASED_HOURS: i64 = 48;
const SLIDES: usize = 5;
const TOP: usize = 10;
const RELEASED: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    UpNext,
    Released,
    Airing,
    TopTen,
    ForYou,
    Sequels,
    Season,
    Upcoming,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Opens {
    OutNow,
    ComingUp,
    Browse(Box<Query>),
}

impl Row {
    pub const ALL: [Self; 8] = [
        Self::UpNext,
        Self::Released,
        Self::Airing,
        Self::TopTen,
        Self::ForYou,
        Self::Sequels,
        Self::Season,
        Self::Upcoming,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::UpNext => "upnext",
            Self::Released => "released",
            Self::Airing => "airing",
            Self::TopTen => "trending",
            Self::ForYou => "foryou",
            Self::Sequels => "sequels",
            Self::Season => "season",
            Self::Upcoming => "upcoming",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::UpNext => "Up next",
            Self::Released => "Recently released",
            Self::Airing => "Airing today",
            Self::TopTen => "Top 10",
            Self::ForYou => "For you",
            Self::Sequels => "Sequels you missed",
            Self::Season => "This season",
            Self::Upcoming => "Upcoming",
        }
    }

    pub fn opens(self, period: Period, clock: &Clock) -> Option<Opens> {
        Some(match self {
            Self::UpNext | Self::ForYou | Self::Sequels => return None,
            Self::Released => Opens::OutNow,
            Self::Airing => Opens::ComingUp,
            Self::TopTen => {
                let sort = if period == Period::AllTime { "popular" } else { "trending" };
                Opens::Browse(Query::sorted(sort).into())
            }
            Self::Season => season_page(clock.season()),
            Self::Upcoming => season_page(clock.next_season()),
        })
    }
}

fn season_page(season: SeasonName) -> Opens {
    let mut query = Query::default();
    query.wanted.season = season.season;
    query.wanted.year = season.year;
    Opens::Browse(query.into())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    Today,
    Week,
    Month,
    AllTime,
}

impl Period {
    pub const ALL: [Self; 4] = [Self::Today, Self::Week, Self::Month, Self::AllTime];

    pub fn sort(self) -> &'static str {
        match self {
            Self::Today => "trending",
            Self::Week => "week",
            Self::Month => "month",
            Self::AllTime => "popular",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Week => "Week",
            Self::Month => "Month",
            Self::AllTime => "All time",
        }
    }

    pub fn ask(self) -> i64 {
        if self == Self::Today { 20 } else { 10 }
    }
}

pub fn top_ten(cards: &[Card]) -> &[Card] {
    &cards[..cards.len().min(TOP)]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub order: Vec<Row>,
    hidden: Vec<String>,
    folded: Vec<String>,
}

fn words_in(saved: Option<&str>) -> Vec<String> {
    let list: Vec<serde_json::Value> = saved.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
    let mut words: Vec<String> = Vec::new();
    for word in list.iter().filter_map(|value| value.as_str()) {
        if !words.iter().any(|known| known == word) {
            words.push(word.into());
        }
    }
    words
}

fn as_list(words: &[impl serde::Serialize]) -> String {
    serde_json::to_string(words).unwrap_or_default()
}

fn switch(words: &mut Vec<String>, row: Row, on: bool) {
    let known = words.iter().any(|word| word == row.id());
    if on && !known {
        words.push(row.id().into());
    } else if !on {
        words.retain(|word| word != row.id());
    }
}

fn arranged(saved: &[String]) -> Vec<Row> {
    let row = |id: &String| Row::ALL.into_iter().find(|row| row.id() == id);
    let mut order: Vec<Row> = saved.iter().filter_map(row).collect();
    for (at, row) in Row::ALL.into_iter().enumerate() {
        if !order.contains(&row) {
            let before =
                Row::ALL[..at].iter().rev().find_map(|earlier| order.iter().position(|known| known == earlier));
            order.insert(before.map_or(0, |at| at + 1), row);
        }
    }
    order
}

impl Layout {
    pub fn read(order: Option<&str>, folded: Option<&str>, hidden: Option<&str>) -> Self {
        Self { order: arranged(&words_in(order)), hidden: words_in(hidden), folded: words_in(folded) }
    }

    pub fn shown(&self, row: Row) -> bool {
        !self.hidden.iter().any(|id| id == row.id())
    }

    pub fn folded(&self, row: Row) -> bool {
        self.folded.iter().any(|id| id == row.id())
    }

    pub fn show(&mut self, row: Row, on: bool) {
        switch(&mut self.hidden, row, !on);
    }

    pub fn fold(&mut self, row: Row, on: bool) {
        switch(&mut self.folded, row, on);
    }

    pub fn move_to(&mut self, row: Row, to: usize) -> bool {
        match moved(&self.order, row, to) {
            Some(order) => {
                self.order = order;
                true
            }
            None => false,
        }
    }

    pub fn reset_order(&mut self) {
        self.order = Row::ALL.into();
    }

    pub fn is_default_order(&self) -> bool {
        self.order == Row::ALL
    }

    pub fn saved_order(&self) -> Option<String> {
        let ids: Vec<_> = self.order.iter().map(|row| row.id()).collect();
        (!self.is_default_order()).then(|| as_list(&ids))
    }

    pub fn saved_folds(&self) -> String {
        as_list(&self.folded)
    }

    pub fn saved_hidden(&self) -> String {
        as_list(&self.hidden)
    }

    pub fn note(&self, row: Row) -> Option<&'static str> {
        match (self.shown(row), self.folded(row)) {
            (false, _) => Some("Off on every device"),
            (_, true) => Some("Folded"),
            _ => None,
        }
    }
}

pub fn moved<T: Copy + PartialEq>(order: &[T], item: T, to: usize) -> Option<Vec<T>> {
    let from = order.iter().position(|known| *known == item)?;
    if to == from || to >= order.len() {
        return None;
    }
    let mut next = order.to_vec();
    next.remove(from);
    next.insert(to, item);
    Some(next)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    Waiting,
    Failed,
    Ready,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowState {
    Nothing,
    Heading,
    Failed,
    Loading,
    Shown,
}

pub fn row_state(row: Row, load: Load, empty: bool, folded: bool) -> RowState {
    let always = matches!(row, Row::Airing | Row::TopTen);
    let quiet = matches!(row, Row::UpNext | Row::ForYou | Row::Sequels);
    match load {
        Load::Waiting if quiet || (folded && row == Row::Released) => RowState::Nothing,
        Load::Ready if empty && !always => RowState::Nothing,
        _ if folded => RowState::Heading,
        Load::Waiting => RowState::Loading,
        Load::Failed => RowState::Failed,
        Load::Ready => RowState::Shown,
    }
}

pub fn up_next_state(queue: Load, resuming: Load, empty: bool, folded: bool) -> RowState {
    let settled = queue != Load::Waiting && resuming != Load::Waiting;
    let failed = settled && (queue == Load::Failed || resuming == Load::Failed);
    match (empty, failed) {
        (true, true) => row_state(Row::UpNext, Load::Failed, true, folded),
        _ if queue == Load::Waiting => RowState::Nothing,
        _ => row_state(Row::UpNext, Load::Ready, empty, folded),
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Told<'a> {
    pub trending: &'a [Card],
    pub queue: &'a [Next],
    pub resuming: &'a [Shelved],
    pub for_you: &'a [Card],
    pub sequels: &'a [Card],
    pub season: &'a [Card],
    pub upcoming: &'a [Card],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Picked<'a> {
    pub resuming: Vec<&'a Shelved>,
    pub for_you: Vec<&'a Card>,
    pub sequels: Vec<&'a Card>,
    pub season: Vec<&'a Card>,
    pub upcoming: Vec<&'a Card>,
}

fn count_once(seen: &mut HashMap<i64, usize>, ids: impl Iterator<Item = i64>) {
    let mut ids: Vec<_> = ids.collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        *seen.entry(id).or_default() += 1;
    }
}

pub fn without_repeats<'a>(told: &Told<'a>, layout: &Layout, clock: &Clock) -> Picked<'a> {
    let queued = |id: i64| told.queue.iter().any(|it| it.anime_id == id);
    let waits =
        |id: i64, episode: Option<i64>| told.queue.iter().any(|it| it.anime_id == id && Some(it.episode) == episode);
    let kept = |item: &&Shelved| {
        !queued(item.id) || item.resume.as_ref().is_some_and(|resume| !waits(item.id, resume.episode))
    };
    let mut picked = Picked { resuming: told.resuming.iter().filter(kept).collect(), ..Picked::default() };
    let mut seen = HashMap::new();
    let slides = hero_slides(told.trending, clock.now());
    let top = told.trending.iter().filter(|card| has_cover(card)).take(TOP);
    let top = top.filter(|_| layout.shown(Row::TopTen));
    count_once(&mut seen, slides.iter().map(|slide| slide.card.id).chain(top.map(|card| card.id)));
    if layout.shown(Row::UpNext) {
        let resuming = picked.resuming.iter().map(|item| item.id);
        count_once(&mut seen, told.queue.iter().map(|it| it.anime_id).chain(resuming));
    }
    let mut fresh = |cards: Vec<&'a Card>, most: usize| {
        let kept: Vec<_> = cards.into_iter().filter(|card| seen.get(&card.id).is_none_or(|n| *n < most)).collect();
        for card in &kept {
            *seen.entry(card.id).or_default() += 1;
        }
        kept
    };
    for row in layout.order.iter().copied().filter(|row| layout.shown(*row)) {
        match row {
            Row::ForYou => picked.for_you = fresh(told.for_you.iter().collect(), 1),
            Row::Sequels => picked.sequels = fresh(told.sequels.iter().collect(), 2),
            Row::Season => picked.season = fresh(told.season.iter().collect(), 2),
            Row::Upcoming => picked.upcoming = fresh(soonest_first(told.upcoming, clock), 2),
            _ => {}
        }
    }
    picked
}

pub fn aired_by(card: &Card, now: i64) -> Option<i64> {
    let next = card.next_episode;
    match next {
        0 => None,
        _ if card.next_airing_at != 0 && card.next_airing_at <= now => Some(next),
        _ => Some(next - 1),
    }
}

pub fn caught_up(card: &Card, now: i64) -> bool {
    let aired = aired_by(card, now).or(card.episodes).unwrap_or(0);
    card.list_status == Some(ListStatus::Completed)
        || card.status.as_deref() == Some("NOT_YET_RELEASED")
        || (card.status.as_deref() == Some("RELEASING") && aired == 0)
        || (aired != 0 && card.progress >= aired)
}

fn has_cover(card: &Card) -> bool {
    card.cover.as_deref().is_some_and(|cover| !cover.is_empty())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide<'a> {
    pub card: &'a Card,
    pub rank: usize,
}

pub fn hero_slides(trending: &[Card], now: i64) -> Vec<Slide<'_>> {
    let ranked = trending.iter().enumerate().map(|(at, card)| Slide { card, rank: at + 1 });
    let mut slides: Vec<_> = ranked.filter(|slide| has_cover(slide.card)).collect();
    let watching = |card: &Card| {
        let active = matches!(card.list_status, Some(ListStatus::Current | ListStatus::Repeating));
        active && card.progress > 0 && !caught_up(card, now)
    };
    if let Some(at) = slides.iter().position(|slide| watching(slide.card)) {
        slides[..=at].rotate_right(1);
    }
    slides.truncate(SLIDES);
    slides
}

pub fn half_watched(resuming: &[Shelved], id: i64, episode: i64) -> bool {
    let resume = resuming.iter().find(|item| item.id == id).and_then(|item| item.resume.as_ref());
    resume.is_some_and(|at| at.episode == Some(episode) && at.position > 0. && !at.watched)
}

pub fn slide_at(slides: &[Slide], picked: Option<i64>) -> usize {
    slides.iter().position(|slide| Some(slide.card.id) == picked).unwrap_or(0)
}

impl Slide<'_> {
    pub fn badge(&self) -> String {
        format!("Trending #{}", self.rank)
    }

    pub fn next_episode(&self, now: i64) -> Option<i64> {
        (!caught_up(self.card, now)).then_some(self.card.progress + 1)
    }

    pub fn facts(&self) -> String {
        let count = episode_count(None, None, self.card.episodes).unwrap_or_default();
        let genres = self.card.genres.iter().take(3).cloned();
        joined([format_name(self.card.format.as_deref()), count].into_iter().chain(genres))
    }

    pub fn score(&self) -> Option<String> {
        let score = self.card.score.filter(|score| *score != 0)?;
        Some(format!("★ {}", tenths(score as f64 / 10.)))
    }

    pub fn synopsis(&self) -> String {
        plain_text(self.card.description.as_deref().unwrap_or_default())
    }
}

fn joined(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub fn plain_text(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some((before, tag)) = rest.split_once('<') {
        text.push_str(before);
        match tag.split_once('>') {
            Some((_, after)) => {
                text.push(' ');
                rest = after;
            }
            None => {
                text.push('<');
                rest = tag;
                break;
            }
        }
    }
    text.push_str(rest);
    super::show::decoded(&text).split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn up_next_summary(items: &[Next]) -> String {
    if items.is_empty() {
        return "Empty".into();
    }
    let count = count_of(items.len() as i64, "episode");
    let left = items.iter().map(|it| (it.minutes as f64 - it.position / 60.).max(0.)).sum::<f64>().round() as i64;
    match (left / 60, left % 60) {
        (0, 0) => count,
        (0, m) => format!("{count} · about {m} min"),
        (h, 0) => format!("{count} · about {h} h"),
        (h, m) => format!("{count} · about {h} h {m} min"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QueueCard<'a> {
    pub first: &'a Next,
    pub more: usize,
}

pub fn queue_cards(items: &[Next]) -> Vec<QueueCard<'_>> {
    let mut cards: Vec<QueueCard> = Vec::new();
    for item in items {
        match cards.iter_mut().find(|card| card.first.anime_id == item.anime_id) {
            Some(card) => card.more += 1,
            None => cards.push(QueueCard { first: item, more: 0 }),
        }
    }
    cards
}

fn card_line(episode: i64, film: bool, position: f64, duration: Option<f64>, waiting: &str, extra: &str) -> String {
    let length = match duration.filter(|length| *length != 0.) {
        _ if position <= 0. => waiting.into(),
        Some(length) => time_left(position, Some(length)),
        None => format!("Paused at {}", clock_time(position)),
    };
    joined([if film { String::new() } else { format!("Ep {episode}") }, length, extra.into()])
}

pub fn watched_percent(position: f64, duration: Option<f64>) -> f64 {
    let length = duration.filter(|length| position > 0. && *length != 0.);
    length.map_or(0., |length| (position / length * 100.).min(100.))
}

impl QueueCard<'_> {
    pub fn line(&self, title_revealed: bool) -> String {
        let item = self.first;
        let minutes = if item.minutes == 0 { String::new() } else { format!("{} min", item.minutes) };
        let after = match self.more {
            0 if item.spoiler && !title_revealed => String::new(),
            0 => item.episode_title.clone(),
            more => format!("{more} more"),
        };
        let extra = joined([if item.downloaded { "Downloaded".into() } else { String::new() }, after]);
        card_line(item.episode, item.film, item.position, Some(item.duration), &minutes, &extra)
    }
}

pub fn continue_episode(item: &Shelved) -> i64 {
    item.resume.as_ref().and_then(|resume| resume.episode).unwrap_or(item.progress + 1)
}

pub fn continue_line(item: &Shelved) -> String {
    let film = is_film(item.format.as_deref(), item.episodes);
    let (position, duration) = item.resume.as_ref().map_or((0., None), |resume| (resume.position, resume.duration));
    let waiting = if film { "Film" } else { "Next episode" };
    card_line(continue_episode(item), film, position, duration, waiting, "")
}

pub fn queue_shows(items: &[Next]) -> Vec<&[Next]> {
    items.chunk_by(|a, b| a.anime_id == b.anime_id).collect()
}

pub fn queue_show_line(items: &[Next]) -> String {
    let minutes: i64 = items.iter().map(|it| it.minutes).sum();
    let ready = items.iter().filter(|it| it.downloaded).count();
    let episodes: Vec<_> = items.iter().map(|it| it.episode).collect();
    joined([
        episode_span(&episodes),
        if minutes > 0 { format!("{minutes} min") } else { String::new() },
        match ready {
            0 => String::new(),
            _ if ready == items.len() => "downloaded".into(),
            _ => format!("{ready} downloaded"),
        },
    ])
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Removal {
    pub episodes: Vec<i64>,
    pub back_to: Option<usize>,
    pub words: String,
}

pub fn removal(items: &[Next], anime_id: i64, episode: Option<i64>, title: &str, film: bool) -> Removal {
    let show = items.iter().filter(|it| it.anime_id == anime_id);
    let count = show.clone().count();
    let episodes: Vec<_> = show.map(|it| it.episode).filter(|n| episode.is_none_or(|only| only == *n)).collect();
    let place = queue_cards(items).iter().position(|card| card.first.anime_id == anime_id);
    let what = episode.filter(|_| !film).map(|episode| format!("episode {episode} of ")).unwrap_or_default();
    Removal {
        back_to: place.filter(|_| episodes.len() == count),
        episodes,
        words: format!("Removed {what}{title} from Up next"),
    }
}

pub fn lined_up_words(added: bool, episodes: &[i64], title: &str, film: bool) -> String {
    let what = match episodes {
        _ if film => title.to_string(),
        [only] => format!("episode {only} of {title}"),
        _ => format!("{} episodes of {title}", episodes.len()),
    };
    if added { format!("Added {what} to Up next") } else { format!("Removed {what} from Up next") }
}

fn by_show(items: &[Next], order: &[i64]) -> Vec<Next> {
    order.iter().flat_map(|id| items.iter().filter(move |it| it.anime_id == *id)).cloned().collect()
}

fn show_order(items: &[Next]) -> Vec<i64> {
    queue_cards(items).iter().map(|card| card.first.anime_id).collect()
}

pub fn queue_with(items: &[Next], added: Next) -> Vec<Next> {
    if items.iter().any(|it| it.anime_id == added.anime_id && it.episode == added.episode) {
        return items.to_vec();
    }
    let mut all = items.to_vec();
    all.push(added);
    let order = show_order(&all);
    all.sort_by_key(|it| it.episode);
    by_show(&all, &order)
}

pub fn queue_moved(items: &[Next], anime_id: i64, to: usize) -> Vec<Next> {
    let mut order = show_order(items);
    order.retain(|id| *id != anime_id);
    order.insert(to.min(order.len()), anime_id);
    by_show(items, &order)
}

pub fn filled_words(added: i64) -> String {
    if added == 0 { "Nothing to add".into() } else { format!("Added {added}") }
}

pub fn clear_words(count: usize) -> String {
    if count == 1 {
        "Removes 1 episode from Up next.".into()
    } else {
        format!("Removes all {count} episodes from Up next.")
    }
}

pub struct Today<'a> {
    pub day: Option<&'a Day>,
    pub next: Option<usize>,
    pub ask_again: bool,
}

pub fn airing_today<'a>(days: &'a [Day], clock: &Clock) -> Today<'a> {
    let date = clock.today().to_string();
    let day = days.iter().find(|day| day.date == date).or_else(|| days.iter().find(|day| day.today));
    let next = day.and_then(|day| day.items.iter().position(|it| it.airing_at > clock.now()));
    Today { day, next, ask_again: day.is_none_or(|day| day.date != date) }
}

pub fn airing_line(item: &Aired, clock: &Clock) -> String {
    format!("{} · Ep {}", clock.time(item.airing_at), item.episode)
}

pub fn recently_released<'a>(items: &'a [Aired], clock: &Clock) -> Vec<&'a Aired> {
    let mut released = out_now(items, RELEASED_HOURS, clock);
    released.truncate(RELEASED);
    released
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Play(i64),
    AddToUpNext(Vec<i64>),
    RemoveFromUpNext(Vec<i64>),
    GoToShow,
    MarkWatched(i64),
    MarkNotWatched(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub note: Option<String>,
    pub act: Act,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Released<'a> {
    pub play: &'a Aired,
    pub film: bool,
    pub started: bool,
    pub percent: f64,
    pub line: String,
    pub badge: Option<String>,
    pub state: Option<ReleaseState>,
    pub menu: Vec<Choice>,
}

impl Released<'_> {
    pub fn watched(&self) -> bool {
        self.state.as_ref().is_some_and(|state| state.tone == Tone::Done)
    }
}

fn span(numbers: &[i64]) -> String {
    match numbers {
        [first, last] => format!("Ep {first} and {last}"),
        [first, .., last] => format!("Ep {first} to {last}"),
        _ => String::new(),
    }
}

pub fn released<'a>(item: &'a Aired, episodes: &[&'a Aired], queued: &[i64], clock: &Clock) -> Released<'a> {
    let mut all = if episodes.is_empty() { vec![item] } else { episodes.to_vec() };
    all.sort_by_key(|it| it.episode);
    let newest = all[all.len() - 1];
    let first = all.iter().copied().find(|it| !it.watched);
    let play = first.unwrap_or(item);
    let numbers =
        |pick: &dyn Fn(&Aired) -> bool| -> Vec<i64> { all.iter().filter(|it| pick(it)).map(|it| it.episode).collect() };
    let unwatched = numbers(&|it| !it.watched);
    let left = left_of(play);
    let film = is_film(play.format.as_deref(), play.show.as_ref().and_then(|show| show.episodes));
    let state = release_state(first.unwrap_or(newest), clock);
    let several = all.len() > 1;
    let fresh = (several && !unwatched.is_empty()).then(|| format!("{} new", unwatched.len()));
    let line = if several {
        joined([span(&numbers(&|_| true)), fresh.clone().unwrap_or_default()])
    } else {
        let episode = if film { String::new() } else { format!("Ep {}", play.episode) };
        joined([episode, left.clone().unwrap_or_else(|| clock.when(play.airing_at))])
    };
    let behind = !several && play.behind > 0 && !play.watched;
    let badge = fresh.or_else(|| behind.then(|| format!("{} behind", play.behind)));
    let started = left.is_some();
    let percent = if started { watched_percent(play.position, Some(play.duration)) } else { 0. };
    let mut told = Released { play, film, started, percent, line, badge, state, menu: Vec::new() };

    let choice = |label: &str, note: Option<String>, act: Act| Choice { label: label.into(), note, act };
    let waiting = numbers(&|it| queued.contains(&it.episode));
    let rest = numbers(&|it| !it.watched && !queued.contains(&it.episode));
    let mut menu = vec![choice(&format!("Play episode {}", play.episode), None, Act::Play(play.episode))];
    if waiting.is_empty() {
        let note = (unwatched.len() > 1).then(|| span(&unwatched));
        let add = if unwatched.is_empty() { vec![play.episode] } else { unwatched };
        menu.push(choice("Add to Up next", note, Act::AddToUpNext(add)));
    } else {
        if let [first, others @ ..] = &rest[..] {
            let note = if others.is_empty() { format!("Episode {first}") } else { span(&rest) };
            menu.push(choice("Add the rest to Up next", Some(note), Act::AddToUpNext(rest.clone())));
        }
        menu.push(choice("Remove from Up next", None, Act::RemoveFromUpNext(waiting)));
    }
    menu.push(choice("Go to show", None, Act::GoToShow));
    let last = newest.episode.max(play.progress);
    let from = play.progress + 1;
    let episode = newest.episode;
    menu.push(if told.watched() {
        let note = if last > episode { format!("Episodes {episode} to {last}") } else { format!("Episode {episode}") };
        choice("Mark not watched", Some(note), Act::MarkNotWatched(episode))
    } else {
        let note = (from < episode).then(|| format!("Episodes {from} to {episode}"));
        choice("Mark watched", note, Act::MarkWatched(episode))
    });
    told.menu = menu;
    told
}

pub fn not_interested_words(title: &str) -> String {
    format!("{title} is hidden from For you and Sequels")
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    fn clock() -> Clock {
        Clock { now_millis: 1_798_545_600_000, zone: TimeZone::UTC, hour24: false }
    }

    fn card(id: i64) -> Card {
        Card { id, title: format!("T{id}"), cover: Some("c".into()), ..Card::default() }
    }

    fn waiting(anime_id: i64, episode: i64) -> Next {
        Next { anime_id, episode, ..Next::default() }
    }

    fn ids(cards: &[&Card]) -> Vec<i64> {
        cards.iter().map(|card| card.id).collect()
    }

    #[test]
    fn a_new_row_lands_after_its_old_neighbour() {
        let layout = Layout::read(Some(r#"["season","upnext","gone",3,"season"]"#), None, Some("nope"));
        let order: Vec<_> = layout.order.iter().map(|row| row.id()).collect();
        let want = ["season", "upcoming", "upnext", "released", "airing", "trending", "foryou", "sequels"];
        assert_eq!(order, want);
        assert!(layout.shown(Row::Season) && !layout.is_default_order());
    }

    #[test]
    fn rows_move_fold_and_hide() {
        let mut layout = Layout::read(None, None, Some(r#"["later"]"#));
        assert_eq!(layout.saved_order(), None);
        assert!(layout.move_to(Row::Upcoming, 0) && !layout.move_to(Row::Upcoming, 8));
        assert_eq!(layout.order[..2], [Row::Upcoming, Row::UpNext]);
        layout.fold(Row::Airing, true);
        assert_eq!((layout.saved_folds().as_str(), layout.note(Row::Airing)), (r#"["airing"]"#, Some("Folded")));
        layout.show(Row::Airing, false);
        assert_eq!(
            (layout.saved_hidden().as_str(), layout.note(Row::Airing)),
            (r#"["later","airing"]"#, Some("Off on every device"))
        );
        layout.reset_order();
        assert!(layout.is_default_order());
    }

    #[test]
    fn a_show_is_not_repeated_down_the_page() {
        let trending = [card(1), card(2)];
        let (for_you, season) = ([card(1), card(3)], [card(1), card(2), card(3)]);
        let queue = [waiting(3, 1)];
        let told = Told { trending: &trending, for_you: &for_you, season: &season, queue: &queue, ..Told::default() };
        let mut layout = Layout::read(None, None, None);
        let picked = without_repeats(&told, &layout, &clock());
        assert_eq!((ids(&picked.for_you), ids(&picked.season)), (vec![], vec![1, 2, 3]));
        layout.show(Row::UpNext, false);
        assert_eq!(ids(&without_repeats(&told, &layout, &clock()).for_you), [3]);
    }

    #[test]
    fn what_you_watch_leads_the_hero() {
        let mut cards: Vec<_> = (1..=7).map(card).collect();
        cards[5] = Card { progress: 2, episodes: Some(12), list_status: Some(ListStatus::Current), ..card(6) };
        let slides = hero_slides(&cards, clock().now());
        assert_eq!(slides.iter().map(|slide| slide.card.id).collect::<Vec<_>>(), [6, 1, 2, 3, 4]);
        assert_eq!((slides[0].badge().as_str(), slides[0].next_episode(0)), ("Trending #6", Some(3)));
        assert_eq!((slide_at(&slides, Some(2)), slide_at(&slides, Some(7)), slide_at(&slides, None)), (2, 0, 0));
    }

    #[test]
    fn a_started_episode_resumes() {
        use crate::server::shows::Resume;
        let resume = Resume { episode: Some(3), position: 40., ..Resume::default() };
        let mut resuming = [Shelved { id: 6, resume: Some(resume.clone()), ..Shelved::default() }];
        assert!(half_watched(&resuming, 6, 3) && !half_watched(&resuming, 6, 4) && !half_watched(&resuming, 7, 3));
        resuming[0].resume = Some(Resume { watched: true, ..resume });
        assert!(!half_watched(&resuming, 6, 3));
    }

    #[test]
    fn a_removal_knows_the_way_back() {
        let items = [waiting(1, 1), waiting(2, 4), waiting(2, 5)];
        assert_eq!(removal(&items, 1, Some(1), "T", true).words, "Removed T from Up next");
        let one = removal(&items, 2, Some(4), "T", false);
        assert_eq!(
            (one.episodes, one.back_to, one.words.as_str()),
            (vec![4], None, "Removed episode 4 of T from Up next")
        );
        let all = removal(&items, 2, None, "T", false);
        assert_eq!((all.episodes, all.back_to, all.words.as_str()), (vec![4, 5], Some(1), "Removed T from Up next"));
    }

    #[test]
    fn an_added_episode_joins_its_show_in_order() {
        let items = [waiting(1, 3), waiting(2, 1)];
        let told = |items: Vec<Next>| items.iter().map(|it| (it.anime_id, it.episode)).collect::<Vec<_>>();
        assert_eq!(told(queue_with(&items, waiting(1, 2))), [(1, 2), (1, 3), (2, 1)]);
        assert_eq!(told(queue_with(&items, waiting(2, 1))), [(1, 3), (2, 1)]);
        assert_eq!(told(queue_moved(&items, 1, 9)), [(2, 1), (1, 3)]);
        assert_eq!(lined_up_words(true, &[1, 2], "T", false), "Added 2 episodes of T to Up next");
        assert_eq!(lined_up_words(true, &[1], "T", true), "Added T to Up next");
    }

    #[test]
    fn a_failed_list_only_says_so_when_nothing_is_there() {
        use Load::*;
        assert_eq!(up_next_state(Failed, Waiting, true, false), RowState::Nothing);
        assert_eq!(up_next_state(Failed, Ready, true, false), RowState::Failed);
        assert_eq!(up_next_state(Failed, Ready, false, false), RowState::Shown);
        assert_eq!(row_state(Row::ForYou, Waiting, true, true), RowState::Nothing);
        assert_eq!(row_state(Row::Season, Waiting, true, true), RowState::Heading);
    }

    #[test]
    fn descriptions_lose_their_marks() {
        assert_eq!(plain_text("One<br><br>\nTwo <i>three</i> <3"), "One Two three <3");
        assert_eq!(plain_text("Tom &amp; Mia<br>R&D &lt;3"), "Tom & Mia R&D <3");
    }
}
