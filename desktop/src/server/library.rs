use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use super::fault::Trouble;
use super::shows::{ListStatus, Resume};
use super::{Client, Items, Reply, Route};

pub const MOST_PER_PAGE: i64 = 200;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(rename_all = "camelCase", default)]
pub struct Page<T: Default> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub per_page: i64,
    pub has_more: bool,
}

shapes! {
    Shelved {
        id: i64,
        title: String,
        romaji: String,
        english: Option<String>,
        native: Option<String>,
        synonyms: Vec<String>,
        cover: Option<String>,
        color: Option<String>,
        episodes: Option<i64>,
        status: Option<ListStatus>,
        progress: i64,
        score: i64,
        next_episode: Option<i64>,
        next_airing_at: Option<i64>,
        format: Option<String>,
        season_year: Option<i64>,
        airing: Option<String>,
        favourite: bool,
        resume: Option<Resume>,
    }

    Counts {
        total: i64,
        statuses: BTreeMap<String, i64>,
        favourites: i64,
        favourite_statuses: BTreeMap<String, i64>,
    }

    Watched {
        anime_id: i64,
        title: String,
        romaji: String,
        english: Option<String>,
        cover: Option<String>,
        thumb: Option<String>,
        ep_key: String,
        episode: i64,
        position: f64,
        duration: Option<f64>,
        percent: f64,
        watched: bool,
        dismissed: bool,
        play_count: i64,
        last_played: i64,
        finished: bool,
        progress: i64,
        list_status: Option<ListStatus>,
        episodes: Option<i64>,
        airing: Option<String>,
        next_episode: Option<i64>,
        next_airing_at: Option<i64>,
    }

    Day { day: String, seconds: f64 }

    WatchTime {
        week_seconds: f64,
        month_seconds: f64,
        total_seconds: f64,
        episodes: i64,
        completed: i64,
        days: Vec<Day>,
    }

    Taste { name: String, seconds: f64, shows: i64 }

    Month { month: String, seconds: f64 }

    Stats {
        total_seconds: f64,
        episodes: i64,
        completed: i64,
        shows: i64,
        genres: Vec<Taste>,
        studios: Vec<Taste>,
        seasons: Vec<Taste>,
        months: Vec<Month>,
    }

    Hidden { anime_id: i64, title: String, cover: Option<String> }

    Imported { entries: i64, favourites: i64, skipped: i64 }

    Next {
        anime_id: i64,
        episode: i64,
        title: String,
        cover: Option<String>,
        episode_title: String,
        minutes: i64,
        position: f64,
        duration: f64,
        spoiler: bool,
        downloaded: bool,
        film: bool,
    }

    Pick { anime_id: i64, episode: i64 }

    After { from_list: bool, next: Option<Next>, then: Option<Next>, no_release: Option<Pick> }

    LocalCount { files: i64, matched: i64, unmatched: i64, missing: i64, bytes: i64, anime: i64 }

    Scan {
        roots: Vec<String>,
        seen: i64,
        video: i64,
        matched: i64,
        unmatched: i64,
        missing: i64,
        took: String,
        errors: Vec<String>,
    }

    Local {
        stats: LocalCount,
        roots: Vec<String>,
        last_scan: Option<Scan>,
        scanning: bool,
        titles_pending: bool,
    }

    LocalFile {
        id: i64,
        path: String,
        size: i64,
        modified: i64,
        anime_id: i64,
        episode: i64,
        season: i64,
        parsed_title: String,
        resolution: String,
        release_group: String,
        confidence: f64,
        missing: bool,
        show_title: String,
        outranked: bool,
    }

    MatchBefore { id: i64, anime_id: i64, episode: i64, confidence: f64 }

    Folder { folder: String, files: i64, first: i64, last: i64, left: i64, before: Vec<MatchBefore> }

    ScanAsked { status: String, roots: Vec<String> }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shelf {
    pub status: Option<ListStatus>,
    pub text: String,
    pub sort: String,
    pub favourites: bool,
    pub formats: Vec<String>,
    pub airing: bool,
    pub on_disk: bool,
    pub years: Vec<i64>,
    pub seasons: Vec<String>,
    pub genres: Vec<String>,
}

impl Shelf {
    fn route(&self) -> Route {
        Route::to("/api/library")
            .maybe("status", self.status)
            .text("q", &self.text)
            .text("sort", &self.sort)
            .flag("fav", self.favourites, "1")
            .list("format", &self.formats)
            .flag("airing", self.airing, "1")
            .flag("disk", self.on_disk, "1")
            .list("year", &self.years)
            .list("season", &self.seasons)
            .list("genre", &self.genres)
    }
}

fn paged(route: Route, page: i64, per_page: i64) -> Route {
    route.number("page", page).number("perPage", per_page)
}

pub enum Forget<'a> {
    Everything,
    Show(i64),
    Episode(i64, &'a str),
}

impl Client {
    pub fn library(&self, shelf: &Shelf, page: i64, per_page: i64) -> Reply<Page<Shelved>> {
        self.get(paged(shelf.route(), page, per_page))
    }

    pub fn whole_library(&self, shelf: &Shelf) -> Reply<Vec<Shelved>> {
        self.every(|page| self.library(shelf, page, MOST_PER_PAGE))
    }

    pub fn every_show(&self) -> Reply<Vec<Shelved>> {
        match self.get::<Items<Shelved>>("/api/library/all") {
            Err(fault) if fault.trouble == Trouble::Missing => self.whole_library(&Shelf::default()),
            told => told.map(|page| page.items),
        }
    }

    pub(crate) fn every<T: Default + DeserializeOwned>(&self, ask: impl Fn(i64) -> Reply<Page<T>>) -> Reply<Vec<T>> {
        let mut all = Vec::new();
        for number in 1..=500 {
            let page = ask(number)?;
            let empty = page.items.is_empty();
            all.extend(page.items);
            if empty || !page.has_more {
                break;
            }
        }
        Ok(all)
    }

    pub fn library_counts(&self) -> Reply<Counts> {
        self.get("/api/library/counts")
    }

    pub fn continue_watching(&self, page: i64, per_page: i64) -> Reply<Page<Shelved>> {
        self.get(paged(Route::to("/api/continue"), page, per_page))
    }

    pub fn dismiss_continue(&self, id: i64, episode: i64, undo: bool) -> Reply<bool> {
        #[derive(Deserialize)]
        struct Told {
            dismissed: bool,
        }
        let body = json!({ "animeId": id, "episode": episode, "undo": undo });
        Ok(self.post::<Told>("/api/continue/dismiss", body)?.dismissed)
    }

    pub fn history(&self, page: i64, per_page: i64) -> Reply<Page<Watched>> {
        self.get(paged(Route::to("/api/history"), page, per_page))
    }

    pub fn watch_time(&self) -> Reply<WatchTime> {
        self.get("/api/history/stats")
    }

    pub fn stats(&self) -> Reply<Stats> {
        self.get("/api/stats")
    }

    pub fn forget_history(&self, what: Forget) -> Reply<i64> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            removed: i64,
        }
        let body = match what {
            Forget::Everything => json!({ "all": true }),
            Forget::Show(id) => json!({ "animeId": id }),
            Forget::Episode(id, key) => json!({ "animeId": id, "epKey": key }),
        };
        Ok(self.post::<Told>("/api/history/forget", body)?.removed)
    }

    pub fn hidden(&self) -> Reply<Vec<Hidden>> {
        Ok(self.get::<Items<Hidden>>("/api/hidden")?.items)
    }

    pub fn export_library(&self, to: &Path, plain: bool) -> Reply<u64> {
        let route = Route::to("/api/library/export").flag("format", plain, "txt");
        self.save(route.as_ref(), to, |_| true)
    }

    pub fn import_library(&self, file: &[u8]) -> Reply<Imported> {
        self.within(600).send_bytes("/api/library/import", "application/octet-stream", file)
    }

    pub fn up_next(&self) -> Reply<Vec<Next>> {
        Ok(self.get::<Items<Next>>("/api/upnext")?.items)
    }

    pub fn add_up_next(&self, id: i64, episode: i64) -> Reply<bool> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            added: bool,
        }
        Ok(self.post::<Told>("/api/upnext", json!({ "animeId": id, "episode": episode }))?.added)
    }

    pub fn add_many_up_next(&self, id: i64, episodes: &[i64]) -> Reply<i64> {
        Ok(self.post::<Added>("/api/upnext", json!({ "animeId": id, "episodes": episodes }))?.added)
    }

    pub fn clear_up_next(&self) -> Reply<()> {
        self.delete::<super::shows::Done>("/api/upnext").map(|_| ())
    }

    pub fn remove_up_next(&self, id: i64, episode: i64) -> Reply<()> {
        let route = Route::to(format!("/api/upnext/{id}")).number("episode", episode);
        self.delete::<super::shows::Done>(route).map(|_| ())
    }

    pub fn move_up_next(&self, id: i64, to: i64) -> Reply<()> {
        self.post::<super::shows::Done>("/api/upnext/move", json!({ "animeId": id, "to": to })).map(|_| ())
    }

    pub fn fill_up_next(&self) -> Reply<i64> {
        Ok(self.poke::<Added>("/api/upnext/fill")?.added)
    }

    pub fn after_episode(&self, id: i64, episode: i64) -> Reply<After> {
        self.get(Route::to("/api/upnext/after").with("id", id).with("episode", episode))
    }

    pub fn local(&self) -> Reply<Local> {
        self.get("/api/local")
    }

    pub fn local_files(&self, id: i64, kind: LocalKind, page: i64, per_page: i64) -> Reply<Page<LocalFile>> {
        let route = Route::to("/api/local/files")
            .number("anime", id)
            .flag("unmatched", kind == LocalKind::Unmatched, "true")
            .flag("missing", kind == LocalKind::Missing, "true");
        self.get(paged(route, page, per_page))
    }

    pub fn scan_local(&self) -> Reply<ScanAsked> {
        self.poke("/api/local/scan")
    }

    pub fn set_local_folders(&self, paths: &[String]) -> Reply<Vec<String>> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            paths: Vec<String>,
        }
        Ok(self.within(120).post::<Told>("/api/local/paths", json!({ "paths": paths }))?.paths)
    }

    pub fn assign_local(&self, file: i64, id: i64, episode: i64) -> Reply<()> {
        let body = json!({ "id": file, "animeId": id, "episode": episode });
        self.post::<super::shows::Done>("/api/local/assign", body).map(|_| ())
    }

    pub fn put_back_local(&self, was: &MatchBefore) -> Reply<()> {
        let body = json!({
            "id": was.id, "animeId": was.anime_id, "episode": was.episode, "confidence": was.confidence,
        });
        self.post::<super::shows::Done>("/api/local/assign", body).map(|_| ())
    }

    pub fn local_folder(&self, file: i64, id: i64, episode: i64) -> Reply<Folder> {
        self.get(Route::to(format!("/api/local/{file}/folder")).with("anime", id).with("episode", episode))
    }

    pub fn assign_local_folder(&self, file: i64, id: i64, episode: i64) -> Reply<Folder> {
        self.post(format!("/api/local/{file}/folder"), json!({ "animeId": id, "episode": episode }))
    }

    pub fn forget_missing_files(&self) -> Reply<i64> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            forgotten: i64,
        }
        Ok(self.poke::<Told>("/api/local/forget")?.forgotten)
    }

    pub fn local_stream_link(&self, file: i64) -> String {
        self.link(&format!("/api/local/{file}/stream"))
    }
}

#[derive(Deserialize)]
struct Added {
    #[serde(default)]
    added: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LocalKind {
    All,
    Unmatched,
    Missing,
}
