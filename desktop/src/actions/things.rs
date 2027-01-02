use std::rc::Rc;

use gpui::{App, Window};

use crate::rules::downloads as pc;
use crate::rules::episodes::{Choice, Mark, Row};
use crate::rules::home::{self, Released};
use crate::rules::library::{self, is_film};
use crate::rules::schedule::Clock;
use crate::rules::show::Poster;
use crate::server::browse::{Card, Media};
use crate::server::downloads::{Better, Queued};
use crate::server::episodes;
use crate::server::library::{Next, Shelved, Watched};
use crate::server::schedule::{Aired, AlertShow, Held};
use crate::server::shows::{ListStatus, Page, Resume, Season};
use crate::state::fetching::{AlertShows, ShowCard, ShowPage};
use crate::state::store;
use crate::system::motion;

pub type Act = Rc<dyn Fn(&mut Window, &mut App)>;
pub type Turn = Rc<dyn Fn(bool, &mut Window, &mut App)>;
pub type Other = Rc<dyn Fn(pc::Act, &mut Window, &mut App)>;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Show {
    pub id: i64,
    pub title: String,
    pub cover: Option<String>,
    pub large: Option<String>,
    pub colour: Option<String>,
    pub format: Option<String>,
    pub airing: Option<String>,
    pub episodes: Option<i64>,
    pub next_episode: i64,
    pub next_airing_at: i64,
    pub status: Option<ListStatus>,
    pub list_known: bool,
    pub progress: i64,
    pub score: Option<i64>,
    pub favourite: Option<bool>,
    pub alert: Option<bool>,
    pub mal: Option<i64>,
    pub resume: Option<Resume>,
    pub suggested: bool,
    pub spot: &'static str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum In {
    #[default]
    List,
    Queue,
    Continue,
    Released,
    Airing,
    History,
}

#[derive(Clone, Default)]
pub struct Episode {
    pub show: Show,
    pub number: i64,
    pub shown: i64,
    pub season: i64,
    pub key: String,
    pub place: In,
    pub out: bool,
    pub watched: bool,
    pub started: bool,
    pub spoiler: bool,
    pub here: bool,
    pub own_file: bool,
    pub title: String,
    pub synopsis: String,
    pub picture: Option<String>,
    pub facts: Vec<String>,
    pub mark: Option<Mark>,
    pub choices: Vec<Choice>,
    pub released: Vec<home::Choice>,
    pub select: Option<Act>,
    pub reveal: Option<Turn>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Loaded {
    Row(pc::Row),
    Wish(Queued, Option<pc::Row>),
    Hold(Held),
    Offer(Better),
    Show(pc::Show),
    Run(pc::Run),
}

#[derive(Clone)]
pub struct Download {
    pub what: Loaded,
    pub card: pc::Card,
    pub select: Option<Act>,
    pub reveal: Option<Turn>,
    pub other: Option<Other>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Episodes {
    pub show: Show,
    pub season: i64,
    pub numbers: Vec<i64>,
    pub mark: Option<Mark>,
}

#[derive(Clone)]
pub enum Thing {
    Show(Show),
    Episode(Box<Episode>),
    Download(Box<Download>),
    Shows(Vec<Show>),
    Episodes(Episodes),
    Downloads(Vec<pc::Row>),
}

impl From<Show> for Thing {
    fn from(show: Show) -> Self {
        Self::Show(show)
    }
}

impl From<Episode> for Thing {
    fn from(episode: Episode) -> Self {
        Self::Episode(Box::new(episode))
    }
}

impl From<Download> for Thing {
    fn from(download: Download) -> Self {
        Self::Download(Box::new(download))
    }
}

pub fn clock() -> Clock {
    let now = jiff::Timestamp::now().as_millisecond();
    Clock { now_millis: now, zone: jiff::tz::TimeZone::system(), hour24: motion::day_clock() }
}

fn word(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

fn above(n: i64) -> Option<i64> {
    (n > 0).then_some(n)
}

impl From<&Card> for Show {
    fn from(card: &Card) -> Self {
        Self {
            id: card.id,
            title: card.title.clone(),
            cover: card.cover.clone(),
            large: card.cover_large.clone(),
            colour: card.color.clone(),
            format: card.format.clone(),
            airing: card.status.clone(),
            episodes: card.episodes,
            next_episode: card.next_episode,
            next_airing_at: card.next_airing_at,
            status: card.list_status,
            list_known: true,
            progress: card.progress,
            favourite: card.favourite,
            alert: card.alert_on,
            mal: card.mal_id,
            ..Self::default()
        }
    }
}

impl From<&Shelved> for Show {
    fn from(item: &Shelved) -> Self {
        Self {
            id: item.id,
            title: item.title.clone(),
            cover: item.cover.clone(),
            colour: item.color.clone(),
            format: item.format.clone(),
            airing: item.airing.clone(),
            episodes: item.episodes,
            next_episode: item.next_episode.unwrap_or(0),
            next_airing_at: item.next_airing_at.unwrap_or(0),
            status: item.status,
            list_known: true,
            progress: item.progress,
            score: Some(item.score),
            favourite: Some(item.favourite),
            resume: item.resume.clone(),
            ..Self::default()
        }
    }
}

impl From<&Page> for Show {
    fn from(page: &Page) -> Self {
        let facts = &page.facts;
        let next = facts.next.clone().unwrap_or_default();
        Self {
            id: page.id,
            title: page.title.clone(),
            cover: page.cover.clone().or_else(|| word(&facts.cover)),
            colour: word(&facts.color),
            format: word(&facts.format),
            airing: page.status.clone().or_else(|| word(&facts.status)),
            episodes: page.episode_count.and_then(above).or(facts.episodes),
            next_episode: next.episode,
            next_airing_at: next.airing_at,
            status: page.list_status,
            list_known: true,
            progress: page.progress,
            score: Some(page.score),
            favourite: Some(page.bookmark.favourite),
            alert: Some(page.notify.on),
            mal: page.mal_id.or(facts.mal_id),
            resume: page.resume.clone(),
            ..Self::default()
        }
    }
}

impl From<&Media> for Show {
    fn from(media: &Media) -> Self {
        let next = media.next_airing_episode.clone().unwrap_or_default();
        let names = [&media.title.user_preferred, &media.title.english, &media.title.romaji];
        Self {
            id: media.id,
            title: names.into_iter().find(|name| !name.is_empty()).cloned().unwrap_or_default(),
            cover: word(&media.cover_image.large),
            large: word(media.cover_image.best()),
            colour: word(&media.cover_image.color),
            format: word(&media.format),
            airing: word(&media.status),
            episodes: media.episodes,
            next_episode: next.episode,
            next_airing_at: next.airing_at,
            mal: media.id_mal,
            ..Self::default()
        }
    }
}

impl From<&Season> for Show {
    fn from(season: &Season) -> Self {
        Self {
            id: season.id,
            title: season.title.clone(),
            cover: season.cover.clone(),
            format: season.format.clone(),
            airing: season.status.clone(),
            episodes: season.episodes,
            status: season.list_status,
            list_known: true,
            progress: season.progress,
            alert: Some(season.alerts),
            ..Self::default()
        }
    }
}

impl From<&Next> for Show {
    fn from(next: &Next) -> Self {
        let format = next.film.then(|| "MOVIE".to_string());
        Self { id: next.anime_id, title: next.title.clone(), cover: next.cover.clone(), format, ..Self::default() }
    }
}

impl From<&Watched> for Show {
    fn from(seen: &Watched) -> Self {
        Self {
            id: seen.anime_id,
            title: seen.title.clone(),
            cover: seen.cover.clone(),
            airing: seen.airing.clone(),
            episodes: seen.episodes,
            next_episode: seen.next_episode.unwrap_or(0),
            next_airing_at: seen.next_airing_at.unwrap_or(0),
            status: seen.list_status,
            list_known: true,
            progress: seen.progress,
            ..Self::default()
        }
    }
}

impl From<&Aired> for Show {
    fn from(aired: &Aired) -> Self {
        let known = aired.show.as_ref().map(Self::from).unwrap_or_default();
        Self {
            id: aired.anime_id,
            title: aired.title.clone(),
            cover: aired.cover.clone().or(known.cover),
            large: aired.cover_large.clone().or(known.large),
            colour: aired.colour.clone().or(known.colour),
            format: aired.format.clone().or(known.format),
            progress: aired.progress,
            alert: Some(aired.alerts),
            ..known
        }
    }
}

impl From<&AlertShow> for Show {
    fn from(show: &AlertShow) -> Self {
        Self {
            id: show.anime_id,
            title: show.title.clone(),
            cover: show.cover.clone(),
            airing: word(&show.status),
            next_episode: show.next_episode,
            next_airing_at: show.next_airing_at,
            status: show.list_status,
            list_known: show.list_known,
            progress: show.progress,
            score: show.list_known.then_some(show.score),
            favourite: show.favourite,
            alert: Some(true),
            ..Self::default()
        }
    }
}

impl Show {
    pub fn named(id: i64, title: &str, cover: Option<&String>) -> Self {
        Self { id, title: title.into(), cover: cover.cloned(), ..Self::default() }
    }

    pub fn spot(self, spot: &'static str) -> Self {
        Self { spot, ..self }
    }

    pub fn suggested(self) -> Self {
        Self { suggested: true, ..self }
    }

    pub fn card(&self) -> Card {
        Card {
            id: self.id,
            title: self.title.clone(),
            cover: self.cover.clone(),
            cover_large: self.large.clone(),
            color: self.colour.clone(),
            format: self.format.clone(),
            status: self.airing.clone(),
            episodes: self.episodes,
            on_list: self.status.is_some(),
            progress: self.progress,
            list_status: self.status,
            alert_on: self.alert,
            favourite: self.favourite,
            mal_id: self.mal,
            next_episode: self.next_episode,
            next_airing_at: self.next_airing_at,
            ..Card::default()
        }
    }

    pub fn shelved(&self) -> Shelved {
        Shelved {
            id: self.id,
            title: self.title.clone(),
            cover: self.cover.clone(),
            color: self.colour.clone(),
            episodes: self.episodes,
            status: self.status,
            progress: self.progress,
            score: self.score.unwrap_or(0),
            next_episode: above(self.next_episode),
            next_airing_at: above(self.next_airing_at),
            format: self.format.clone(),
            airing: self.airing.clone(),
            favourite: self.favourite == Some(true),
            resume: self.resume.clone(),
            ..Shelved::default()
        }
    }

    pub fn film(&self) -> bool {
        is_film(self.format.as_deref(), self.episodes)
    }

    pub fn play(&self, clock: &Clock) -> Option<(i64, bool)> {
        let next = Poster::of(&self.card(), clock).next?;
        let half = self.resume.as_ref().filter(|half| !half.watched && half.episode == Some(next));
        Some((next, half.is_some_and(|half| half.position > 0.)))
    }

    pub fn aired(&self, clock: &Clock) -> Option<i64> {
        let (next, at) = (above(self.next_episode), above(self.next_airing_at));
        library::aired_of(self.episodes, next, at, self.airing.as_deref(), clock.now())
    }

    pub fn now(&self, cx: &App) -> Self {
        let mut show = self.clone();
        if let Some(card) = store::known(&ShowCard(self.id), cx) {
            show.fill(Self::from(&*card));
        }
        if let Some(page) = store::known(&ShowPage(self.id), cx) {
            let page = Self::from(&*page);
            if !show.list_known || store::is_current(&ShowPage(self.id), cx) {
                show.list_known = true;
                show.status = page.status;
                show.progress = page.progress;
                show.score = page.score;
                show.favourite = page.favourite;
                show.alert = page.alert;
            }
            show.fill(page);
        }
        if let Some(alerts) = store::known(&AlertShows, cx).filter(|_| show.alert.is_none()) {
            show.alert = Some(alerts.shows.iter().any(|other| other.anime_id == self.id));
        }
        show
    }

    fn fill(&mut self, other: Self) {
        let text = |own: &mut Option<String>, other: Option<String>| {
            if own.is_none() {
                *own = other;
            }
        };
        if self.title.is_empty() {
            self.title = other.title;
        }
        if !self.list_known && other.list_known {
            (self.status, self.progress, self.list_known) = (other.status, other.progress, true);
            self.score = self.score.or(other.score);
        }
        text(&mut self.cover, other.cover);
        text(&mut self.large, other.large);
        text(&mut self.colour, other.colour);
        text(&mut self.format, other.format);
        text(&mut self.airing, other.airing);
        self.episodes = self.episodes.or(other.episodes);
        self.mal = self.mal.or(other.mal);
        self.favourite = self.favourite.or(other.favourite);
        self.resume = self.resume.take().or(other.resume);
        if self.next_episode == 0 {
            (self.next_episode, self.next_airing_at) = (other.next_episode, other.next_airing_at);
        }
    }
}

impl Episode {
    pub fn new(show: Show, number: i64) -> Self {
        Self { show, number, shown: number, key: number.to_string(), out: true, ..Self::default() }
    }

    pub fn listed(show: &Show, episode: &episodes::Episode, row: &Row) -> Self {
        Self {
            shown: row.shown,
            key: episode.ep_key.clone(),
            out: row.out,
            watched: episode.watched,
            started: episode.resumable,
            spoiler: row.hidden,
            here: episode.on_disk,
            own_file: episode.local,
            title: row.title.clone(),
            synopsis: row.synopsis.clone(),
            picture: episode.still.clone(),
            facts: row.facts.iter().map(|(_, words)| words.clone()).collect(),
            mark: Some(row.mark.clone()),
            choices: row.choices.clone(),
            ..Self::new(show.clone(), episode.number)
        }
    }

    pub fn queued(next: &Next) -> Self {
        let place = In::Queue;
        let started = next.position > 0.;
        let (title, spoiler, here) = (next.episode_title.clone(), next.spoiler, next.downloaded);
        Self { place, started, title, spoiler, here, ..Self::new(Show::from(next), next.episode) }
    }

    pub fn resuming(item: &Shelved) -> Self {
        let number = home::continue_episode(item);
        let started = item.resume.as_ref().is_some_and(|half| half.position > 0.);
        Self { place: In::Continue, started, ..Self::new(Show::from(item), number) }
    }

    pub fn released(told: &Released) -> Self {
        Self {
            place: In::Released,
            watched: told.watched(),
            started: told.started,
            released: told.menu.clone(),
            ..Self::new(Show::from(told.play), told.play.episode)
        }
    }

    pub fn airing(aired: &Aired) -> Self {
        let (out, watched, started) = (aired.out, aired.watched, aired.position > 0.);
        Self { place: In::Airing, out, watched, started, ..Self::new(Show::from(aired), aired.episode) }
    }

    pub fn seen(seen: &Watched) -> Self {
        Self {
            key: seen.ep_key.clone(),
            place: In::History,
            watched: seen.watched || seen.finished,
            started: seen.position > 0. && !seen.finished,
            picture: seen.thumb.clone(),
            ..Self::new(Show::from(seen), seen.episode)
        }
    }
}

impl Download {
    pub fn new(what: Loaded, card: pc::Card) -> Self {
        Self { what, card, select: None, reveal: None, other: None }
    }

    pub fn entry(entry: &pc::Entry, card: pc::Card) -> Self {
        let what = match &entry.item {
            pc::Item::Download(row, _) => Loaded::Row(row.clone()),
            pc::Item::Wish(wish, got) => Loaded::Wish(wish.clone(), got.clone()),
        };
        Self::new(what, card)
    }

    pub fn show(&self) -> Show {
        let (id, title, cover) = match &self.what {
            Loaded::Row(row) => (row.anime_id, &row.title, row.cover.as_ref()),
            Loaded::Wish(wish, _) => (wish.anime_id, &wish.title, wish.cover.as_ref()),
            Loaded::Hold(hold) => (hold.anime_id, &hold.title, hold.cover.as_ref()),
            Loaded::Offer(offer) => (offer.anime_id, &offer.title, offer.cover.as_ref()),
            Loaded::Show(show) => (show.anime_id, &show.title, show.cover.as_ref()),
            Loaded::Run(run) => (run.anime_id, &run.title, run.cover.as_ref()),
        };
        Show::named(id, title, cover)
    }

    pub fn episode(&self) -> Option<i64> {
        let number = match &self.what {
            Loaded::Row(row) => row.episodes.first().and_then(|key| key.trim().parse().ok()),
            Loaded::Wish(wish, _) => Some(wish.episode),
            Loaded::Hold(hold) => Some(hold.episode),
            _ => None,
        };
        number.filter(|number| *number > 0)
    }

    pub fn release(&self) -> (String, i64) {
        match &self.what {
            Loaded::Row(row) => (row.info_hash.clone(), row.wish.as_ref().map_or(0, |wish| wish.season)),
            Loaded::Wish(wish, _) => (wish.info_hash.clone(), wish.season),
            _ => (String::new(), 0),
        }
    }

    pub fn rows(&self) -> Vec<pc::Row> {
        match &self.what {
            Loaded::Row(row) => vec![row.clone()],
            Loaded::Show(show) => show.rows.clone(),
            Loaded::Wish(_, got) => got.iter().cloned().collect(),
            _ => Vec::new(),
        }
    }
}

impl Thing {
    pub fn title(&self) -> String {
        match self {
            Self::Show(show) => show.title.clone(),
            Self::Episode(it) if it.show.film() => it.show.title.clone(),
            Self::Episode(it) if it.place == In::List => {
                let number = format!("Episode {}", it.shown);
                let title = it.title.trim();
                let known = !it.spoiler && !title.is_empty() && !title.eq_ignore_ascii_case(&number);
                if known { format!("{number} · {title}") } else { number }
            }
            Self::Episode(it) => format!("{} · Ep {}", it.show.title, it.shown),
            Self::Download(it) => it.card.menu_title.clone(),
            Self::Shows(shows) => library::count_of(shows.len() as i64, "show"),
            Self::Episodes(some) => library::count_of(some.numbers.len() as i64, "episode"),
            Self::Downloads(rows) => library::count_of(pc::episodes_in(rows) as i64, "episode"),
        }
    }

    pub fn show(&self) -> Option<Show> {
        match self {
            Self::Show(show) => Some(show.clone()),
            Self::Episode(it) => Some(it.show.clone()),
            Self::Download(it) => Some(it.show()),
            Self::Episodes(some) => Some(some.show.clone()),
            Self::Shows(_) | Self::Downloads(_) => None,
        }
    }

    pub fn name(&self) -> String {
        match self {
            Self::Show(show) => format!("{}-show-{}", show.spot, show.id),
            Self::Episode(it) => format!("{}-{:?}-{}-{}", it.show.spot, it.place, it.show.id, it.number),
            Self::Download(it) => format!("pc-{}-{}", it.show().id, it.episode().unwrap_or(0)),
            Self::Shows(_) => "shows".into(),
            Self::Episodes(some) => format!("episodes-{}", some.show.id),
            Self::Downloads(_) => "downloads".into(),
        }
    }
}
