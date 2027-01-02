use std::sync::Arc;

use gpui::SharedString;
use serde::Deserialize;

use super::panels::desk::this_one;
use crate::rules::downloads::span;
use crate::rules::episodes as list;
use crate::rules::library::clock_time;
use crate::rules::skipping::first_or_last;
use crate::rules::watching;
use crate::server::episodes::Episodes;
use crate::server::library::{After, Pick};
use crate::server::settings::Prefs;
use crate::server::shows::{Franchise, Page};
use crate::server::watch::{self, Chapter, Media};
use crate::server::watching::{Outside, Session};
use crate::state::places::Watch as Place;
use crate::video::preview::Arrived;
use crate::video::{self as file, FileFacts};

const STARTED: &str = "The video stopped and can't go on.";
const NOT_STARTED: &str = "This release doesn't play.";

pub fn media(file: FileFacts) -> Media {
    let chapter = |one: file::Chapter| Chapter { title: one.title, start: one.start, end: one.end };
    Media {
        duration: file.length,
        width: i64::from(file.width),
        height: i64::from(file.height),
        pixel_shape: file.pixel_shape,
        transfer: file.transfer,
        chapters: file.chapters.into_iter().map(chapter).collect(),
    }
}

pub fn parts(told: &watch::Arrived, playing: f64) -> Arrived {
    if told.complete {
        return Arrived::Whole;
    }
    let spans: Vec<_> = told.bytes.iter().map(|part| (part.from.max(0) as u64, part.to.max(0) as u64)).collect();
    if spans.is_empty() { Arrived::Unknown } else { Arrived::Parts { spans, playing } }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub title: SharedString,
    pub show: i64,
    pub episode: i64,
    pub shown: i64,
    pub name: Option<SharedString>,
    pub line: SharedString,
    pub beside: SharedString,
    pub film: bool,
    pub previous: Option<i64>,
    pub previous_words: SharedString,
    pub next: Option<Pick>,
    pub next_words: SharedString,
    pub first_or_last: bool,
    pub scored: bool,
    pub alerting: bool,
    pub cover: SharedString,
    pub still: SharedString,
    pub total: i64,
    pub lone: bool,
}

impl Facts {
    pub fn panel(&self) -> (&'static str, &'static str) {
        if self.lone { ("info", this_one(self.film)) } else { ("list-video", "Episodes") }
    }
}

fn lone(film: bool, listed: usize, total: i64) -> bool {
    listed <= 1 && (total == 1 || film && total == 0)
}

#[derive(Clone, Default)]
pub struct Told {
    pub page: Option<Arc<Page>>,
    pub list: Option<Arc<Episodes>>,
    pub seasons: Option<Arc<Franchise>>,
    pub after: Option<Arc<After>>,
    pub later: Option<Arc<Episodes>>,
    pub prefs: Option<Arc<Prefs>>,
    pub inside: Vec<i64>,
}

fn same<T>(one: &Option<Arc<T>>, other: &Option<Arc<T>>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        (None, None) => true,
        _ => false,
    }
}

impl PartialEq for Told {
    fn eq(&self, other: &Self) -> bool {
        same(&self.page, &other.page)
            && same(&self.list, &other.list)
            && same(&self.seasons, &other.seasons)
            && same(&self.after, &other.after)
            && same(&self.later, &other.later)
            && same(&self.prefs, &other.prefs)
            && self.inside == other.inside
    }
}

pub fn ends(episode: i64, inside: &[i64]) -> (i64, i64) {
    match inside {
        [first, .., last] if inside.contains(&episode) => (*first, *last),
        _ => (episode, episode),
    }
}

fn beside(episode: i64, inside: &[i64]) -> String {
    let Some(at) = inside.iter().position(|one| *one == episode) else { return String::new() };
    let named = |some: &[i64]| {
        let keys: Vec<String> = some.iter().map(i64::to_string).collect();
        format!("episode{} {}", if some.len() > 1 { "s" } else { "" }, span(&keys))
    };
    match (&inside[..at], &inside[at + 1..]) {
        ([], []) => String::new(),
        ([], after) => format!("This video also holds {}.", named(after)),
        (before, _) => {
            let play = if before.len() > 1 { "play" } else { "plays" };
            format!("In one video with {}, which {play} first.", named(before))
        }
    }
}

pub fn gather(place: &Place, told: &Told, next: (Option<Pick>, Option<String>), now: i64) -> Facts {
    let empty = Episodes::default();
    let items = told.list.as_deref().unwrap_or(&empty).items.as_slice();
    let this = items.iter().find(|episode| episode.number == place.episode);
    let shown = this.map_or(place.episode, list::shown_number);
    let name = this.and_then(list::title).map(str::to_string);
    let page = told.page.as_deref();
    let total = page.and_then(|page| page.facts.episodes.or(page.episodes)).unwrap_or_default();
    let film = page.is_some_and(|page| page.facts.format == "MOVIE");
    let (from, until) = ends(place.episode, &told.inside);
    let previous = watching::previous(items, from, now);
    let status = page.map(|page| page.facts.status.as_str()).unwrap_or_default();
    let cover = page.map(|page| page.facts.cover.clone()).unwrap_or_default();
    let stills = this.and_then(|episode| episode.still.clone()).filter(|still| !still.is_empty());
    let banner = page.map(|page| page.facts.banner.clone()).filter(|banner| !banner.is_empty());
    Facts {
        title: page.map(|page| page.title.clone()).unwrap_or_default().into(),
        show: place.show,
        episode: place.episode,
        shown,
        line: line(shown, name.as_deref(), film, total).into(),
        name: name.map(Into::into),
        film,
        previous: previous.map(|episode| episode.number),
        previous_words: previous
            .map(|episode| format!("Previous: Episode {}", list::shown_number(episode)))
            .unwrap_or_default()
            .into(),
        next: next.0,
        next_words: next.1.unwrap_or_default().into(),
        beside: beside(place.episode, &told.inside).into(),
        first_or_last: [from, until].into_iter().any(|one| first_or_last(one, total, status == "FINISHED")),
        scored: page.is_some_and(|page| page.score > 0),
        alerting: page.is_some_and(|page| page.notify.on),
        still: stills.or(banner).unwrap_or_else(|| cover.clone()).into(),
        cover: cover.into(),
        total,
        lone: lone(film, items.len(), total),
    }
}

fn line(shown: i64, name: Option<&str>, film: bool, total: i64) -> String {
    match name {
        _ if film && total <= 1 => "Film".into(),
        Some(name) => format!("{shown}. {name}"),
        None => format!("Episode {shown}"),
    }
}

pub fn outside_moved(told: &Outside, show: i64, episode: i64) -> bool {
    let goes_on = told.running || told.next;
    goes_on && told.shown && told.anime_id != 0 && (told.anime_id, told.episode) != (show, episode)
}

pub fn outside_line(told: &Outside, facts: &Facts) -> String {
    let here = told.anime_id == 0 || (told.anime_id, told.episode) == (facts.show, facts.episode);
    let title = if told.anime_id == 0 || told.anime_id == facts.show { &*facts.title } else { told.title.as_str() };
    let episode = match here {
        true if facts.film => String::new(),
        true => format!("Episode {}", facts.shown),
        false => format!("Episode {}", told.episode),
    };
    [episode.as_str(), title].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub fn group(release: &str) -> Option<&str> {
    release.strip_prefix('[')?.split_once(']').map(|(group, _)| group).filter(|group| !group.is_empty())
}

#[derive(Deserialize)]
struct Delay {
    #[serde(default)]
    group: String,
    delay: f64,
}

pub fn kept_delay(saved: &str, release: &str) -> Option<f64> {
    let kept: Delay = serde_json::from_str(saved).ok()?;
    let ours = group(release)? == kept.group && kept.delay.is_finite();
    ours.then_some(kept.delay)
}

pub fn file_of(session: &Session) -> String {
    match session.info_hash.as_str() {
        "" => format!("{} {}", session.source, session.title),
        hash => format!("{hash} {}", session.file_index),
    }
}

pub fn trouble_words(played: bool) -> &'static str {
    if played { STARTED } else { NOT_STARTED }
}

pub fn stops_early(at: f64, length: f64) -> String {
    format!("This file stops early, at {} of {}. It may be incomplete.", clock_time(at), clock_time(length))
}

pub fn stays_over(to: f64, length: f64) -> bool {
    length > 0. && to >= length - 1.
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::episodes::Episode;

    #[test]
    fn skipping_on_after_the_end_changes_nothing() {
        assert!(stays_over(40., 40.) && stays_over(39.2, 40.));
        assert!(!stays_over(35., 40.) && !stays_over(0., 40.) && !stays_over(5., 0.));
    }

    #[test]
    fn another_player_is_followed_once_the_next_episode_shows() {
        let told = |episode, running, next, shown| Outside {
            anime_id: 7,
            episode,
            title: "Show".into(),
            running,
            next,
            shown,
            ..Outside::default()
        };
        assert!(!outside_moved(&told(4, true, false, true), 7, 4));
        assert!(!outside_moved(&told(5, true, false, false), 7, 4));
        assert!(outside_moved(&told(5, true, false, true), 7, 4));
        assert!(!outside_moved(&told(5, false, false, true), 7, 4));
        let facts = Facts { title: "Show".into(), show: 7, episode: 4, shown: 4, ..Facts::default() };
        assert_eq!(outside_line(&Outside::default(), &facts), "Episode 4 · Show");
        assert_eq!(outside_line(&told(5, true, false, false), &facts), "Episode 5 · Show");
        let other = Outside { anime_id: 9, episode: 1, title: "Other".into(), ..Outside::default() };
        assert_eq!(outside_line(&other, &facts), "Episode 1 · Other");
        assert_eq!(outside_line(&told(4, true, false, true), &Facts { film: true, ..facts }), "Show");
    }

    #[test]
    fn the_delay_is_kept_for_one_group() {
        let saved = r#"{"group":"Group","delay":1.5}"#;
        assert_eq!(kept_delay(saved, "[Group] Show - 04.mkv"), Some(1.5));
        assert_eq!(kept_delay(saved, "[Other] Show - 04.mkv"), None);
        assert_eq!(kept_delay(saved, "Show.S01E04.mkv"), None);
        assert_eq!(kept_delay("nonsense", "[Group] x"), None);
    }

    #[test]
    fn a_file_is_known_by_its_release_and_place() {
        let torrent = |hash: &str, at| Session { info_hash: hash.into(), file_index: at, ..Session::default() };
        let own = |title: &str| Session { source: "local".into(), title: title.into(), ..Session::default() };
        assert_eq!(file_of(&torrent("aa", 1)), file_of(&torrent("aa", 1)));
        assert_ne!(file_of(&torrent("aa", 1)), file_of(&torrent("aa", 2)));
        assert_ne!(file_of(&torrent("aa", 1)), file_of(&torrent("bb", 1)));
        assert_ne!(file_of(&own("one.mkv")), file_of(&own("two.mkv")));
        assert!(!file_of(&Session::default()).is_empty());
    }

    #[test]
    fn one_film_stands_alone_and_films_in_parts_or_a_new_show_do_not() {
        assert!(lone(true, 1, 1) && lone(true, 1, 0) && lone(false, 1, 1));
        assert!(!lone(true, 3, 3) && !lone(true, 1, 2) && !lone(true, 2, 0));
        assert!(!lone(false, 1, 0) && !lone(false, 1, 12));
    }

    #[test]
    fn a_line_says_the_number_and_the_name() {
        assert_eq!(line(13, Some("Name"), false, 28), "13. Name");
        assert_eq!(line(13, None, false, 28), "Episode 13");
        assert_eq!(line(1, Some("Name"), true, 1), "Film");
    }

    #[test]
    fn facts_come_before_the_page_has_loaded() {
        let place = Place::new(7, 2);
        let facts = gather(&place, &Told::default(), (None, None), 0);
        assert_eq!((facts.show, facts.episode, facts.line.as_ref()), (7, 2, "Episode 2"));
        assert!(facts.previous.is_none() && facts.title.is_empty());
    }

    #[test]
    fn the_previous_episode_is_named() {
        let items = (1..=3).map(|number| Episode { number, display: number + 10, ..Episode::default() }).collect();
        let list = Some(Arc::new(Episodes { items, ..Episodes::default() }));
        let facts = gather(&Place::new(7, 2), &Told { list, ..Told::default() }, (None, None), 0);
        assert_eq!((facts.previous, facts.previous_words.as_ref()), (Some(1), "Previous: Episode 11"));
        assert_eq!(facts.shown, 12);
    }

    #[test]
    fn preview_pictures_know_what_has_arrived() {
        let bytes = vec![watch::Piece { from: 0, to: 900 }, watch::Piece { from: 5000, to: 6000 }];
        let told = watch::Arrived { bytes, length: 9000, ..watch::Arrived::default() };
        assert_eq!(parts(&told, 12.), Arrived::Parts { spans: vec![(0, 900), (5000, 6000)], playing: 12. });
        assert_eq!(parts(&watch::Arrived { complete: true, ..told }, 12.), Arrived::Whole);
        assert_eq!(parts(&watch::Arrived::default(), 0.), Arrived::Unknown);
    }

    #[test]
    fn the_file_is_told_with_its_chapters() {
        let chapters = vec![file::Chapter { title: "Opening".into(), start: 60., end: 150. }];
        let told = FileFacts { length: 1420., width: 1920, height: 1080, chapters, ..FileFacts::default() };
        let media = media(told);
        assert_eq!((media.duration, media.width, media.height), (1420., 1920, 1080));
        assert_eq!(media.chapters, [Chapter { title: "Opening".into(), start: 60., end: 150. }]);
    }

    #[test]
    fn a_video_with_more_episodes_says_so() {
        assert_eq!(beside(213, &[212, 213]), "In one video with episode 212, which plays first.");
        assert_eq!(beside(212, &[212, 213]), "This video also holds episode 213.");
        assert_eq!(beside(224, &[222, 223, 224]), "In one video with episodes 222–223, which play first.");
        assert_eq!(beside(222, &[222, 223, 224]), "This video also holds episodes 223–224.");
        assert_eq!((beside(5, &[]), beside(5, &[5]), beside(9, &[212, 213])), Default::default());
    }

    #[test]
    fn the_previous_episode_is_before_the_whole_video() {
        assert_eq!((ends(3, &[2, 3]), ends(3, &[]), ends(3, &[8, 9])), ((2, 3), (3, 3), (3, 3)));
        let items = (1..=4).map(|number| Episode { number, ..Episode::default() }).collect();
        let list = Some(Arc::new(Episodes { items, ..Episodes::default() }));
        let told = Told { list, inside: vec![2, 3], ..Told::default() };
        assert_eq!(gather(&Place::new(7, 3), &told, (None, None), 0).previous, Some(1));
    }
}
