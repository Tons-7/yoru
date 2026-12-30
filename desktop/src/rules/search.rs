use std::cmp::Ordering;
use std::time::Duration;

use super::library::{format_name, grouped};
use super::schedule::{ALREADY_OUT, Clock, START_GROUPS, start_group};
use crate::server::browse::{Card, Count, Filters, Found, Studio, Wanted};
use crate::server::library::Shelved;
use crate::server::rooms::RoomLink;
use crate::server::shows::ListStatus;

pub const BOX_WAIT: Duration = Duration::from_millis(350);
pub const PAGE_WAIT: Duration = Duration::from_millis(250);
pub const COUNT_WAIT: Duration = Duration::from_millis(800);
pub const COUNT_AGAIN: Duration = Duration::from_secs(5);
pub const COUNT_TRIES: usize = 48;
pub const PER_PAGE: i64 = 42;
pub const BOX_PER_PAGE: i64 = 8;

pub const TOO_SHORT: &str = "Type at least 2 letters to search.";
pub const JAPANESE_ORDER: &str = "This list is too long to sort by English names, so it uses the Japanese ones. \
                                  Add a filter to make it shorter.";

const IN_LIBRARY: usize = 3;
const IN_ALL: usize = 5;
const RECENT: usize = 5;
const TAGS_FOUND: usize = 24;
const MOST_COUNTED: i64 = 5000;

const POPULAR_TAGS: [&str; 24] = [
    "Isekai",
    "Yuri",
    "Boys' Love",
    "Iyashikei",
    "Shounen",
    "Seinen",
    "Shoujo",
    "Josei",
    "School",
    "Reincarnation",
    "Super Power",
    "Time Manipulation",
    "Military",
    "Historical",
    "Female Protagonist",
    "Female Harem",
    "Male Harem",
    "Cute Girls Doing Cute Things",
    "Tragedy",
    "Survival",
    "Revenge",
    "Detective",
    "Martial Arts",
    "Video Games",
];

pub const SORTS: [(&str, &str); 8] = [
    ("popular", "Most popular"),
    ("trending", "Trending"),
    ("score", "Highest rated"),
    ("favourites", "Most favourited"),
    ("newest", "Newest"),
    ("oldest", "Oldest"),
    ("title", "Title A to Z"),
    ("episodes", "Most episodes"),
];

fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

pub fn long_enough(text: &str) -> bool {
    length(text.trim()) >= 2
}

pub fn too_short(text: &str) -> bool {
    length(text.trim()) == 1 && link_in(text).is_none()
}

pub fn searches(text: &str) -> bool {
    long_enough(text) && link_in(text).is_none()
}

pub fn keeps_old_rows(before: &str, now: &str) -> bool {
    let (before, now) = (before.to_lowercase(), now.to_lowercase());
    length(&before) >= 2 && (now.starts_with(&before) || before.starts_with(&now))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
    AniList(i64),
    MyAnimeList(i64),
    Room(RoomLink),
}

impl Link {
    pub fn words(&self) -> &'static str {
        match self {
            Self::AniList(_) => "Open this AniList link",
            Self::MyAnimeList(_) => "Open this MyAnimeList link",
            Self::Room(_) => "Join this watch-together room",
        }
    }
}

fn show_link(text: &str) -> Option<Link> {
    let lower = text.to_ascii_lowercase();
    let found = |site: &str| {
        lower.match_indices(site).find_map(|(at, _)| {
            let before = lower[..at].strip_suffix("www.").unwrap_or(&lower[..at]);
            let begins = before.chars().next_back().is_none_or(|last| last == '/' || last.is_whitespace());
            let id = lower[at + site.len()..].split(|letter: char| !letter.is_ascii_digit()).next()?;
            id.parse::<i64>().ok().filter(|_| begins).map(|id| (at, id))
        })
    };
    let anilist = found("anilist.co/anime/").map(|(at, id)| (at, Link::AniList(id)));
    let mal = found("myanimelist.net/anime/").map(|(at, id)| (at, Link::MyAnimeList(id)));
    anilist.into_iter().chain(mal).min_by_key(|(at, _)| *at).map(|(_, link)| link)
}

pub fn link_in(text: &str) -> Option<Link> {
    show_link(text).or_else(|| RoomLink::read(text).map(Link::Room))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Show<'a> {
    Found(&'a Card),
    Mine(&'a Shelved),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit<'a> {
    pub show: Show<'a>,
    pub status: Option<ListStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fact {
    pub text: String,
    pub airing: bool,
}

impl<'a> Hit<'a> {
    fn found(card: &'a Card) -> Self {
        Self { show: Show::Found(card), status: card.list_status }
    }

    fn mine(item: &'a Shelved) -> Self {
        Self { show: Show::Mine(item), status: item.status }
    }

    pub fn id(&self) -> i64 {
        match self.show {
            Show::Found(card) => card.id,
            Show::Mine(item) => item.id,
        }
    }

    pub fn title(&self) -> &'a str {
        match self.show {
            Show::Found(card) => &card.title,
            Show::Mine(item) => &item.title,
        }
    }

    pub fn cover(&self) -> Option<&'a str> {
        match self.show {
            Show::Found(card) => card.thumb.as_deref().or(card.cover.as_deref()),
            Show::Mine(item) => item.cover.as_deref(),
        }
    }

    pub fn colour(&self) -> Option<&'a str> {
        match self.show {
            Show::Found(card) => card.color.as_deref(),
            Show::Mine(item) => item.color.as_deref(),
        }
    }

    pub fn facts(&self) -> Vec<Fact> {
        let started = |card: &Card| card.start_date.get(..4).and_then(|year| year.parse().ok());
        let (format, year, episodes, airing) = match self.show {
            Show::Found(card) => (&card.format, card.season_year.or(started(card)), card.episodes, &card.status),
            Show::Mine(item) => (&item.format, item.season_year, item.episodes, &item.airing),
        };
        let some = |n: Option<i64>| n.filter(|n| *n != 0);
        let count = match (some(episodes), airing.as_deref()) {
            (Some(1), _) => "1 ep".into(),
            (Some(n), _) => format!("{} eps", grouped(n)),
            (_, Some("RELEASING")) => "Airing".into(),
            (_, Some("NOT_YET_RELEASED")) => "Upcoming".into(),
            _ => String::new(),
        };
        let year = some(year).map(|year| year.to_string()).unwrap_or_default();
        [format_name(format.as_deref()), year, count]
            .into_iter()
            .filter(|text| !text.is_empty())
            .map(|text| Fact { airing: text == "Airing", text })
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Answers<'a> {
    pub all: Option<&'a [Card]>,
    pub all_failed: bool,
    pub all_old: bool,
    pub mine: Option<&'a [Shelved]>,
    pub mine_failed: bool,
    pub mine_old: bool,
}

fn has(hits: &[Hit], id: i64) -> bool {
    hits.iter().any(|hit| hit.id() == id)
}

fn library_first<'a>(cards: &'a [Card], mine: &'a [Shelved]) -> (Vec<Hit<'a>>, Vec<Hit<'a>>) {
    let mut own: Vec<Hit> = Vec::new();
    for item in mine.iter().filter(|item| item.status.is_some()) {
        if !has(&own, item.id) {
            let known = cards.iter().rfind(|card| card.id == item.id);
            own.push(Hit { status: item.status, ..known.map_or(Hit::mine(item), Hit::found) });
        }
    }
    for card in cards.iter().filter(|card| card.list_status.is_some()) {
        if !has(&own, card.id) {
            own.push(Hit::found(card));
        }
    }
    let rest = cards.iter().filter(|card| !has(&own, card.id)).map(Hit::found).collect();
    (own, rest)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxNote {
    Searching,
    SavedOnly,
    NothingSaved,
    Failed,
    Nothing,
}

impl BoxNote {
    pub fn text(self, typed: &str) -> String {
        match self {
            Self::Searching => "Searching all anime…".into(),
            Self::SavedOnly => "Couldn't search AniList. Showing what Yoru has saved.".into(),
            Self::NothingSaved => "Couldn't search AniList, and nothing saved matches.".into(),
            Self::Failed => "Couldn't search AniList.".into(),
            Self::Nothing => format!("Nothing matches “{}”.", typed.trim()),
        }
    }

    pub fn can_try_again(self) -> bool {
        matches!(self, Self::SavedOnly | Self::NothingSaved | Self::Failed)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoxRows<'a> {
    pub library: Vec<Hit<'a>>,
    pub all: Vec<Hit<'a>>,
    pub all_heading: bool,
    pub note: Option<BoxNote>,
}

pub fn box_rows<'a>(told: &Answers<'a>) -> BoxRows<'a> {
    let (cards, mine) = (told.all.unwrap_or_default(), told.mine.unwrap_or_default());
    let (own, _) = library_first(&[], mine);
    let (library, others) = own.split_at(own.len().min(IN_LIBRARY));
    let pool: Vec<Hit> = if told.all_failed {
        mine.iter().map(Hit::mine).collect()
    } else {
        let shaped = |card: &'a Card| own.iter().find(|hit| hit.id() == card.id).copied().unwrap_or(Hit::found(card));
        cards.iter().map(shaped).chain(others.iter().copied()).collect()
    };
    let mut all: Vec<Hit> = Vec::new();
    for hit in pool {
        if all.len() < IN_ALL && !has(library, hit.id()) && !has(&all, hit.id()) {
            all.push(hit);
        }
    }
    let nothing = library.is_empty() && all.is_empty();
    let old = nothing && (told.all_old || told.mine_old);
    let waiting = !told.all_failed && (told.all.is_none() || old);
    let note = match (told.all_failed, nothing) {
        (true, false) => Some(BoxNote::SavedOnly),
        (true, true) if told.mine.is_some() && !told.mine_failed && !told.mine_old => Some(BoxNote::NothingSaved),
        (true, true) => Some(BoxNote::Failed),
        _ if waiting => all.is_empty().then_some(BoxNote::Searching),
        (_, true) => Some(BoxNote::Nothing),
        _ => None,
    };
    BoxRows { all_heading: !all.is_empty() || waiting || told.all_failed, library: library.to_vec(), all, note }
}

pub fn see_all_words(typed: &str) -> String {
    format!("See all results for “{}”", typed.trim())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Marked {
    #[default]
    None,
    Show(i64),
    SeeAll,
}

impl BoxRows<'_> {
    pub fn ids(&self) -> Vec<i64> {
        self.library.iter().chain(&self.all).map(Hit::id).collect()
    }
}

impl Marked {
    pub fn place(self, ids: &[i64]) -> Option<usize> {
        match self {
            Self::None => None,
            Self::Show(id) => ids.iter().position(|known| *known == id),
            Self::SeeAll => Some(ids.len()),
        }
    }

    fn at(ids: &[i64], place: usize) -> Self {
        ids.get(place).map_or(Self::SeeAll, |id| Self::Show(*id))
    }

    pub fn down(self, ids: &[i64]) -> Self {
        Self::at(ids, self.place(ids).map_or(0, |place| place + 1))
    }

    pub fn up(self, ids: &[i64]) -> Self {
        let above = self.place(ids).and_then(|place| place.checked_sub(1));
        above.map_or(Self::None, |place| Self::at(ids, place))
    }
}

pub fn read_recent(saved: Option<&str>) -> Vec<String> {
    let list: Vec<serde_json::Value> = saved.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
    list.iter().filter_map(|value| value.as_str()).take(RECENT).map(str::to_string).collect()
}

pub fn remember(recent: &[String], text: &str) -> Vec<String> {
    let text = text.trim();
    if !long_enough(text) {
        return recent.to_vec();
    }
    let others = recent.iter().filter(|known| known.to_lowercase() != text.to_lowercase()).cloned();
    std::iter::once(text.to_string()).chain(others).take(RECENT).collect()
}

pub fn forget(recent: &[String], text: &str) -> Vec<String> {
    recent.iter().filter(|known| *known != text).cloned().collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Genres,
    Tags,
    Formats,
    Statuses,
    Studio,
    Year,
    Season,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub filter: Filter,
    pub value: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Query {
    pub wanted: Wanted,
    pub studio_name: String,
    pub page: i64,
}

pub fn sentence_case(value: &str) -> String {
    let text = value.replace('_', " ").to_lowercase();
    let mut letters = text.chars();
    letters.next().map(|first| first.to_ascii_uppercase()).into_iter().chain(letters).collect()
}

pub fn choice_label(filter: Filter, value: &str) -> String {
    match (filter, value) {
        (Filter::Formats, "TV" | "TV_SHORT" | "MOVIE" | "SPECIAL" | "OVA" | "ONA" | "MUSIC") => {
            format_name(Some(value))
        }
        (Filter::Statuses, "RELEASING") => "Airing".into(),
        (Filter::Statuses, "NOT_YET_RELEASED") => "Upcoming".into(),
        (Filter::Statuses, "HIATUS") => "On hiatus".into(),
        (Filter::Genres | Filter::Tags | Filter::Studio | Filter::Year, _) => value.into(),
        _ => sentence_case(value),
    }
}

fn switched(values: &mut Vec<String>, value: &str) {
    match values.iter().position(|known| known == value) {
        Some(at) => _ = values.remove(at),
        None => values.push(value.into()),
    }
}

impl Query {
    pub fn sorted(sort: &str) -> Self {
        Self { wanted: Wanted { sort: sort.into(), ..Wanted::default() }, ..Self::default() }
    }

    pub fn page(&self) -> i64 {
        self.page.max(1)
    }

    pub fn on_page(&self, page: i64) -> Self {
        Self { page, ..self.clone() }
    }

    pub fn with_text(&self, typed: &str) -> Self {
        let text = if long_enough(typed) { typed } else { "" };
        if text == self.wanted.text {
            return self.clone();
        }
        Self { wanted: Wanted { text: text.into(), ..self.wanted.clone() }, page: 0, ..self.clone() }
    }

    pub fn with_sort(&self, sort: &str) -> Self {
        Self { wanted: Wanted { sort: sort.into(), ..self.wanted.clone() }, page: 0, ..self.clone() }
    }

    pub fn with_studio(&self, studio: Option<&Studio>) -> Self {
        let (id, name) = studio.map_or((0, ""), |studio| (studio.id, &studio.name));
        Self { wanted: Wanted { studio: id, ..self.wanted.clone() }, studio_name: name.into(), page: 0 }
    }

    pub fn toggled(&self, filter: Filter, value: &str) -> Self {
        let mut query = self.on_page(0);
        let wanted = &mut query.wanted;
        match filter {
            Filter::Genres => switched(&mut wanted.genres, value),
            Filter::Tags => switched(&mut wanted.tags, value),
            Filter::Formats => switched(&mut wanted.formats, value),
            Filter::Statuses => switched(&mut wanted.statuses, value),
            Filter::Studio => return self.with_studio(None),
            Filter::Year => {
                let year = value.parse().unwrap_or(0);
                wanted.year = if wanted.year == year { 0 } else { year };
            }
            Filter::Season if wanted.season == value => wanted.season.clear(),
            Filter::Season => wanted.season = value.into(),
        }
        query
    }

    pub fn without_filters(&self) -> Self {
        let Wanted { text, sort, .. } = self.wanted.clone();
        Self { wanted: Wanted { text, sort, ..Wanted::default() }, ..Self::default() }
    }

    pub fn for_grid(&self) -> Wanted {
        Wanted { text: String::new(), ..self.wanted.clone() }
    }

    pub fn chips(&self) -> Vec<Chip> {
        let wanted = &self.wanted;
        let chip = |filter, value: &str, label: String| Chip { filter, value: value.into(), label };
        let each = |filter, values: &[String]| -> Vec<Chip> {
            values.iter().map(|value| chip(filter, value, choice_label(filter, value))).collect()
        };
        let mut chips = each(Filter::Genres, &wanted.genres);
        chips.extend(each(Filter::Tags, &wanted.tags));
        chips.extend(each(Filter::Formats, &wanted.formats));
        chips.extend(each(Filter::Statuses, &wanted.statuses));
        if wanted.studio != 0 {
            let id = wanted.studio.to_string();
            let name = if self.studio_name.is_empty() { &id } else { &self.studio_name };
            chips.push(chip(Filter::Studio, &id, format!("Studio: {name}")));
        }
        if wanted.year != 0 {
            chips.extend(each(Filter::Year, &[wanted.year.to_string()]));
        }
        if !wanted.season.is_empty() {
            chips.extend(each(Filter::Season, std::slice::from_ref(&wanted.season)));
        }
        chips
    }

    pub fn filtered(&self) -> bool {
        !self.chips().is_empty()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Trail {
    back: Vec<Query>,
    here: Query,
    ahead: Vec<Query>,
}

impl Trail {
    pub fn starting(query: Query) -> Self {
        Self { here: query, ..Self::default() }
    }

    pub fn here(&self) -> &Query {
        &self.here
    }

    pub fn go(&mut self, query: Query) {
        if query != self.here {
            self.back.push(std::mem::replace(&mut self.here, query));
            self.ahead.clear();
        }
    }

    pub fn type_text(&mut self, typed: &str) {
        if link_in(typed).is_none() {
            self.here = self.here.with_text(typed);
        }
    }

    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_go_forward(&self) -> bool {
        !self.ahead.is_empty()
    }

    pub fn go_back(&mut self) -> bool {
        let Some(query) = self.back.pop() else { return false };
        self.ahead.push(std::mem::replace(&mut self.here, query));
        true
    }

    pub fn go_forward(&mut self) -> bool {
        let Some(query) = self.ahead.pop() else { return false };
        self.back.push(std::mem::replace(&mut self.here, query));
        true
    }

    pub fn field_text(&self, field: &str) -> String {
        if self.here.with_text(field) == self.here { field.into() } else { self.here.wanted.text.clone() }
    }
}

pub fn sort_choices(told: &[String], searching: bool) -> Vec<(String, String)> {
    let known: Vec<String> = SORTS.iter().map(|(value, _)| value.to_string()).collect();
    let sorts = if told.is_empty() { &known } else { told };
    let first = searching.then(|| (String::new(), sort_label("", true)));
    first.into_iter().chain(sorts.iter().map(|sort| (sort.clone(), sort_label(sort, searching)))).collect()
}

pub fn sort_label(sort: &str, searching: bool) -> String {
    match SORTS.iter().find(|(value, _)| *value == sort) {
        Some((_, label)) => (*label).into(),
        None if !sort.is_empty() => sentence_case(sort),
        None if searching => "Best match".into(),
        None => SORTS[0].1.into(),
    }
}

pub fn genre_choices(told: &Filters, adult: bool) -> Vec<&str> {
    told.genres.iter().map(String::as_str).filter(|genre| adult || *genre != "Hentai").collect()
}

fn letter_order(letter: char) -> (usize, char) {
    const MARKS: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    match MARKS.chars().position(|mark| mark == letter) {
        Some(at) => (at, ' '),
        None => (MARKS.len() + usize::from(!letter.is_ascii_digit()), letter),
    }
}

fn by_name(a: &str, b: &str) -> Ordering {
    let letters = |text: &str| text.to_lowercase().chars().map(letter_order).collect::<Vec<_>>();
    letters(a).cmp(&letters(b)).then_with(|| b.cmp(a))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagChoices {
    pub all: Vec<String>,
    pub popular: Vec<String>,
}

impl TagChoices {
    pub fn read(told: &Filters) -> Self {
        let mut all: Vec<_> = told.tags.iter().filter(|tag| !tag.is_adult).map(|tag| tag.name.clone()).collect();
        all.sort_by(|a, b| by_name(a, b));
        let popular = POPULAR_TAGS.iter().map(|tag| tag.to_string()).filter(|tag| all.contains(tag)).collect();
        Self { all, popular }
    }

    pub fn shown(&self, typed: &str, chosen: &[String]) -> Vec<String> {
        let term = typed.trim().to_lowercase();
        if term.is_empty() {
            let chosen = chosen.iter().filter(|tag| !self.popular.contains(tag));
            return chosen.chain(&self.popular).cloned().collect();
        }
        self.all.iter().filter(|tag| tag.to_lowercase().contains(&term)).take(TAGS_FOUND).cloned().collect()
    }

    pub fn hint(&self) -> String {
        format!("Search {} tags…", self.all.len())
    }
}

pub fn field_hint(anime_known: i64) -> String {
    match anime_known {
        1000.. => format!("Search {} anime", grouped(anime_known / 1000 * 1000)),
        _ => "Search anime".into(),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub count: Option<i64>,
    pub capped: bool,
    pub last_page: Option<i64>,
    pub ask: bool,
    pub keep: bool,
}

pub fn tally(found: Option<&Found>, told: Option<&Count>, query: &Query) -> Tally {
    let (page, by_studio) = (query.page(), query.wanted.studio != 0);
    let before = (page - 1) * PER_PAGE;
    let more = found.is_some_and(|found| found.has_more);
    let past_end = page > 1 && found.is_some_and(|found| found.items.is_empty());
    let fits = |told: &Count| {
        told.capped || if more { told.count > page * PER_PAGE } else { !past_end || told.count <= before }
    };
    let told = told.filter(|told| fits(told));
    let exact = found.filter(|_| !more && !past_end && !by_studio).map(|found| before + found.items.len() as i64);
    let count = if by_studio {
        found.and_then(|found| found.total).filter(|total| *total != 0)
    } else {
        exact.or(told.map(|told| told.count))
    };
    let last_page = match found {
        _ if past_end => None,
        Some(_) if !more => Some(page),
        _ => count.map(|count| page.max((count + PER_PAGE - 1).div_euclid(PER_PAGE))),
    };
    Tally {
        count,
        capped: told.is_some_and(|told| told.capped) || count.is_some_and(|count| count >= MOST_COUNTED),
        last_page,
        ask: (more || past_end) && !by_studio && told.is_none(),
        keep: exact.is_some(),
    }
}

impl Tally {
    fn number(&self) -> Option<String> {
        self.count.map(|count| format!("{}{}", grouped(count), if self.capped { "+" } else { "" }))
    }

    pub fn line(&self, found: Option<&Found>, page: i64) -> Option<String> {
        let found = found.filter(|found| !found.items.is_empty())?;
        match self.number() {
            Some(number) => Some(format!("{number} {}", if self.count == Some(1) { "result" } else { "results" })),
            None => found.has_more.then(|| format!("{}+ results", grouped(page * PER_PAGE))),
        }
    }

    pub fn button(&self, found: Option<&Found>, settled: bool) -> String {
        let Some(found) = found.filter(|_| settled) else { return "Show results".into() };
        match self.number() {
            _ if found.items.is_empty() => "Nothing matches".into(),
            Some(number) => format!("Show {number} anime"),
            None if found.has_more => format!("Show {}+ anime", found.items.len()),
            None => "Show results".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Results<'a> {
    pub library: Vec<Hit<'a>>,
    pub all: Vec<Hit<'a>>,
    pub saved_only: bool,
    pub waiting: bool,
    pub nothing: bool,
}

pub fn uses_library(query: &Query) -> bool {
    long_enough(&query.wanted.text) && !query.filtered()
}

pub fn results<'a>(query: &Query, told: &Answers<'a>) -> Results<'a> {
    let ready = long_enough(&query.wanted.text);
    let with_mine = uses_library(query);
    let cards = told.all.filter(|_| ready);
    let failed = ready && told.all_failed && told.all.is_none();
    let mine = told.mine.filter(|_| with_mine).unwrap_or_default();
    let mixed = if query.wanted.sort.is_empty() || failed { mine } else { &[] };
    let (library, mut all) = if query.page() > 1 {
        let others = |card: &&Card| !mixed.iter().any(|item| item.status.is_some() && item.id == card.id);
        let cards = cards.unwrap_or_default();
        let left: Vec<Hit> = cards.iter().filter(others).map(Hit::found).collect();
        (Vec::new(), if left.is_empty() { cards.iter().map(Hit::found).collect() } else { left })
    } else {
        library_first(cards.unwrap_or_default(), mixed)
    };
    let empty = library.is_empty() && all.is_empty();
    let old = (cards.is_some() && told.all_old) || (with_mine && told.mine_old);
    let waiting = !failed && (cards.is_none() || (old && empty));
    let mine_waiting = with_mine && told.mine.is_none() && !told.mine_failed;
    let nothing = !waiting && !(ready && told.all_failed) && !mine_waiting && empty;
    if failed && query.page() == 1 {
        all = mine.iter().filter(|item| item.status.is_none()).map(Hit::mine).collect();
    }
    Results { saved_only: failed && !all.is_empty(), library, all, waiting, nothing }
}

pub struct Nothing {
    pub title: String,
    pub hint: &'static str,
    pub can_clear: bool,
}

pub fn nothing_found(query: &Query, searching: bool) -> Nothing {
    let filtered = query.filtered();
    if query.page() > 1 {
        return Nothing { title: "Nothing more on this page".into(), hint: "", can_clear: false };
    }
    let (title, hint) = match (searching, filtered) {
        (true, true) => ("", "Check the spelling, or try removing a filter."),
        (true, false) => ("", "Check the spelling, or try the Japanese title."),
        (false, true) => ("Nothing matched", "Try removing a filter."),
        (false, false) => ("Nothing matched", ""),
    };
    let typed = query.wanted.text.trim();
    let title = if searching { format!("Nothing found for “{typed}”") } else { title.into() };
    Nothing { title, hint, can_clear: filtered }
}

pub fn coming_groups<'a>(
    cards: &'a [Card],
    query: &Query,
    clock: &Clock,
) -> Option<Vec<(&'static str, Vec<&'a Card>)>> {
    let waiting = |card: &&Card| card.status.as_deref() == Some("NOT_YET_RELEASED");
    let next = clock.next_season();
    let coming_season = query.wanted.season == next.season && query.wanted.year == next.year;
    if !coming_season && !cards.iter().all(|card| waiting(&card)) {
        return None;
    }
    let group = |name: &'static str| {
        let cards = cards.iter().filter(waiting).filter(|card| start_group(card, clock) == name);
        (name, cards.collect::<Vec<_>>())
    };
    let mut groups: Vec<_> = START_GROUPS.into_iter().map(group).collect();
    groups.push((ALREADY_OUT, cards.iter().filter(|card| !waiting(card)).collect()));
    groups.retain(|(_, cards)| !cards.is_empty());
    Some(groups)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Surprise {
    Show(i64),
    LoadFirst,
    Ask { genres: Vec<String>, format: String, year: i64 },
}

fn drawn<T>(items: &[T], chance: f64) -> Option<&T> {
    let at = (chance.clamp(0., 1.) * items.len() as f64) as usize;
    items.get(at.min(items.len().saturating_sub(1)))
}

pub fn surprise(query: &Query, loaded: &[Card], chance: f64) -> Surprise {
    let wanted = &query.wanted;
    let narrowed =
        !wanted.tags.is_empty() || !wanted.statuses.is_empty() || wanted.studio != 0 || !wanted.season.is_empty();
    if narrowed {
        return surprise_from(loaded, chance).map_or(Surprise::LoadFirst, Surprise::Show);
    }
    Surprise::Ask {
        genres: wanted.genres.clone(),
        format: drawn(&wanted.formats, chance).cloned().unwrap_or_default(),
        year: wanted.year,
    }
}

pub fn surprise_from(loaded: &[Card], chance: f64) -> Option<i64> {
    drawn(loaded, chance).map(|card| card.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: i64, list_status: Option<ListStatus>) -> Card {
        Card { id, list_status, ..Card::default() }
    }

    fn typed(text: &str) -> Query {
        Query::default().with_text(text)
    }

    #[test]
    fn links_are_known_among_words() {
        assert_eq!(link_in("see www.AniList.co/anime/154587/Frieren"), Some(Link::AniList(154587)));
        assert_eq!(link_in("https://myanimelist.net/anime/5?x"), Some(Link::MyAnimeList(5)));
        assert_eq!(link_in("notanilist.co/anime/5"), None);
        let room = RoomLink { base: "http://a:1".into(), code: "abc123".into(), key: "k-_9".into() };
        assert_eq!(link_in("http://a:1/together/abc123?k=k-_9&x"), Some(Link::Room(room)));
        assert_eq!(link_in("http://a/together/abc12é?k=1"), None);
    }

    #[test]
    fn one_letter_is_too_short() {
        assert!(too_short(" a ") && !too_short("") && !too_short("ab") && long_enough("😀"));
        assert!(!searches("anilist.co/anime/1"));
    }

    #[test]
    fn rows_stay_while_the_word_grows() {
        assert!(keeps_old_rows("fr", "Frieren") && keeps_old_rows("frieren", "fri"));
        assert!(!keeps_old_rows("f", "frieren") && !keeps_old_rows("solo", "frieren"));
    }

    #[test]
    fn answers_from_afar_never_move_the_library() {
        let status = Some(ListStatus::Current);
        let mine: Vec<_> = (6..=9).map(|id| Shelved { id, status, ..Shelved::default() }).collect();
        let all: Vec<_> = (1..=9).map(|id| card(id, if id > 3 { status } else { None })).collect();
        let before = box_rows(&Answers { mine: Some(&mine), ..Answers::default() });
        assert_eq!((before.ids(), before.note), (vec![6, 7, 8, 9], None));
        let after = box_rows(&Answers { all: Some(&all), mine: Some(&mine), ..Answers::default() });
        assert_eq!(after.ids(), [6, 7, 8, 1, 2, 3, 4, 5]);
        assert_eq!(after.all[3].status, status);
        assert_eq!(box_rows(&Answers::default()).note, Some(BoxNote::Searching));
        let failed = box_rows(&Answers { mine: Some(&[]), all_failed: true, ..Answers::default() });
        assert_eq!(failed.note, Some(BoxNote::NothingSaved));
    }

    #[test]
    fn the_mark_walks_and_stops_at_the_ends() {
        let ids = [7, 9];
        let steps = [Marked::Show(7), Marked::Show(9), Marked::SeeAll, Marked::SeeAll];
        let mut marked = Marked::None;
        for step in steps {
            marked = marked.down(&ids);
            assert_eq!(marked, step);
        }
        assert_eq!(marked.up(&ids), Marked::Show(9));
        assert_eq!(Marked::Show(7).up(&ids), Marked::None);
        assert_eq!(Marked::Show(5).down(&ids), Marked::Show(7));
    }

    #[test]
    fn recent_searches_keep_five() {
        let mut recent = read_recent(Some(r#"["one", 3, "two"]"#));
        for text in ["three", " ONE ", "four", "five", "six", "x"] {
            recent = remember(&recent, text);
        }
        assert_eq!(recent, ["six", "five", "four", "ONE", "three"]);
        assert_eq!(forget(&recent, "four").len(), 4);
        assert!(read_recent(Some("{}")).is_empty());
    }

    #[test]
    fn filters_switch_on_and_off() {
        let studio = Studio { id: 7, name: "MAPPA".into() };
        let query = typed("ab").on_page(3).toggled(Filter::Genres, "Drama").with_studio(Some(&studio));
        let query = query.toggled(Filter::Year, "2024").toggled(Filter::Season, "FALL");
        let labels: Vec<_> = query.chips().into_iter().map(|chip| chip.label).collect();
        assert_eq!((labels.join(", ").as_str(), query.page()), ("Drama, Studio: MAPPA, 2024, Fall", 1));
        let bare = query.chips().iter().fold(query.clone(), |query, chip| query.toggled(chip.filter, &chip.value));
        assert_eq!(bare, typed("ab"));
        assert_eq!(query.with_sort("score").without_filters(), typed("ab").with_sort("score"));
        assert!(query.filtered() && !bare.filtered() && query.for_grid().text.is_empty());
    }

    #[test]
    fn the_way_back_skips_typing() {
        let mut trail = Trail::starting(Query::sorted("popular"));
        trail.type_text("fr");
        trail.type_text("frieren ");
        trail.type_text("anilist.co/anime/1");
        assert!(!trail.can_go_back() && trail.here().wanted.text == "frieren ");
        let filtered = trail.here().toggled(Filter::Genres, "Drama");
        trail.go(filtered.clone());
        trail.go(filtered.on_page(2));
        trail.go(filtered.on_page(2));
        assert!(trail.go_back() && trail.here() == &filtered);
        assert!(trail.go_back() && !trail.go_back() && trail.go_forward());
        assert_eq!((trail.field_text("x"), trail.field_text("frieren ")), ("frieren ".into(), "frieren ".into()));
        trail.go(Query::default());
        assert!(!trail.can_go_forward());
    }

    #[test]
    fn sorts_offer_the_best_match_while_searching() {
        assert_eq!(sort_choices(&[], true)[0], (String::new(), "Best match".into()));
        assert_eq!((sort_choices(&[], false).len(), sort_label("", false)), (8, "Most popular".into()));
    }

    #[test]
    fn a_surprise_respects_the_filters() {
        let cards = [card(4, None), card(5, None)];
        let narrow = Query::default().toggled(Filter::Tags, "Isekai");
        assert_eq!(surprise(&narrow, &cards, 0.99), Surprise::Show(5));
        assert_eq!(surprise(&narrow, &[], 0.5), Surprise::LoadFirst);
        let wide = Query::default().toggled(Filter::Formats, "TV").toggled(Filter::Formats, "OVA");
        assert_eq!(surprise(&wide, &cards, 0.), Surprise::Ask { genres: vec![], format: "TV".into(), year: 0 });
    }
}
