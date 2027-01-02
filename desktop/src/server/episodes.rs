use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Answer, Client, Reply, Route};

words! {
    Audio { Sub = "sub", Dub = "dub", Either = "either" }
}

shapes! {
    Episode {
        anime_id: i64,
        ep_key: String,
        number: i64,
        display: i64,
        absolute: Option<i64>,
        title_en: Option<String>,
        title_ja: Option<String>,
        overview: Option<String>,
        still: Option<String>,
        air_date: Option<i64>,
        runtime: Option<i64>,
        planned: bool,
        found: bool,
        missing: bool,
        checked_at: i64,
        filler: String,
        recap: bool,
        watched: bool,
        position: f64,
        duration: f64,
        resumable: bool,
        on_disk: bool,
        local: bool,
        spoiler: bool,
        score: Option<f64>,
        forum_url: Option<String>,
    }

    Episodes {
        items: Vec<Episode>,
        count: i64,
        titles_pending: bool,
        airing_due: bool,
        derive_pending: bool,
    }

    Fact {
        number: i64,
        title_en: Option<String>,
        title_ja: Option<String>,
        still: Option<String>,
        watched: bool,
        position: f64,
        duration: f64,
        spoiler: bool,
    }

    ShowFacts { stills: bool, episodes: BTreeMap<String, Fact> }

    AllFacts { shows: BTreeMap<String, ShowFacts> }

    Torrent {
        title: String,
        info_hash: String,
        size: i64,
        seeders: i64,
        leechers: i64,
        seeders_known: bool,
        downloads: i64,
        category: String,
        trusted: bool,
        remake: bool,
        published: String,
        link: String,
        indexer: String,
        trackers: Vec<String>,
    }

    Rejection { rule: String, reason: String }

    Release {
        #[serde(rename = "Torrent")]
        torrent: Torrent,
        #[serde(rename = "Release")]
        named: Named,
        #[serde(rename = "SeaDexBest")]
        sea_dex_best: bool,
        #[serde(rename = "SeaDexGroup")]
        sea_dex_group: bool,
        #[serde(rename = "SeaDexListed")]
        sea_dex_listed: bool,
        #[serde(rename = "SeaDexNotes")]
        sea_dex_notes: String,
        #[serde(rename = "SeaDexCompare")]
        sea_dex_compare: Vec<String>,
        #[serde(rename = "SeaDexIncomplete")]
        sea_dex_incomplete: bool,
        #[serde(rename = "TotalEpisodes")]
        total_episodes: i64,
        #[serde(rename = "RuntimeMinutes")]
        runtime_minutes: i64,
        #[serde(rename = "Confirmed")]
        confirmed: bool,
        #[serde(rename = "WrongShow")]
        wrong_show: bool,
        #[serde(rename = "WrongFilm")]
        wrong_film: bool,
        #[serde(rename = "ByHand")]
        by_hand: bool,
        held: bool,
        score: f64,
        reasons: Vec<String>,
        playable: bool,
        auto_pick: bool,
        blocked: String,
        rejections: Vec<Rejection>,
        fallback: bool,
    }

    Asked { found: i64, dropped: i64, problem: String }

    Releases {
        queries: Vec<String>,
        results: Vec<Release>,
        best: Option<Release>,
        problem: String,
        asked: Option<Asked>,
    }

    Skip { kind: String, start: f64, end: f64, source: String, id: String }

    Skips { ranges: Vec<Skip>, finding: bool, later: bool, failed: bool, share: bool }

    SkipMarked { ok: bool, start: f64, end: f64, snapped: String }

    SkipFinder { available: bool, missing: bool }

    Marked { anime_id: i64, episode: i64, watched: bool, undo: Option<Before>, kept: String }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[cfg_attr(test, derive(Serialize))]
#[serde(rename_all = "PascalCase", default)]
pub struct Named {
    pub raw: String,
    pub title: String,
    pub group: String,
    pub season: i64,
    pub season_end: i64,
    pub special: bool,
    pub part: i64,
    pub episode: i64,
    pub episode_end: i64,
    pub version: i64,
    pub resolution: String,
    pub source: String,
    pub codec: String,
    pub bit_depth: i64,
    pub dual_audio: bool,
    pub subtitles: Vec<String>,
    pub hard_sub: bool,
    pub batch: bool,
    pub extension: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Before {
    pub listed: bool,
    pub status: String,
    pub progress: i64,
    pub started_at: String,
    pub completed_at: String,
    pub repeat: i64,
    pub from_repeat: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raised: Option<i64>,
    pub followed: bool,
    pub watched: bool,
    pub dismissed: bool,
    pub rewatch: bool,
    pub up_next: Vec<i64>,
    pub place: i64,
    pub begun: Vec<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub later: Vec<PlanBefore>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PlanBefore {
    pub episode: i64,
    pub season: i64,
    pub start_at: i64,
    pub info_hash: String,
    pub release: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Search {
    Usual,
    Words(String),
    Magnet(String),
}

impl Client {
    pub fn episodes(&self, id: i64) -> Reply<Answer<Episodes>> {
        self.within(60).look(Route::to("/api/episodes").with("id", id))
    }

    pub fn episode_facts(&self) -> Reply<BTreeMap<String, ShowFacts>> {
        Ok(self.get::<AllFacts>("/api/episodes/downloads")?.shows)
    }

    pub fn releases(
        &self,
        id: i64,
        episode: i64,
        season: i64,
        audio: Option<Audio>,
        search: &Search,
    ) -> Reply<Releases> {
        let route = Route::to("/api/episode/sources")
            .with("id", id)
            .with("episode", episode)
            .number("season", season)
            .maybe("audio", audio);
        let slow = self.within(180).once();
        match search {
            Search::Usual => slow.get(route),
            Search::Words(text) => slow.poke(route.with("q", text)),
            Search::Magnet(link) => slow.poke(route.with("magnet", link)),
        }
    }

    pub fn mark_watched(&self, id: i64, episode: i64, undoable: bool) -> Reply<Marked> {
        let body = json!({ "animeId": id, "episode": episode, "watched": true, "undoable": undoable });
        self.post("/api/watched", body)
    }

    pub fn mark_unwatched(&self, id: i64, episode: i64, through: i64) -> Reply<Marked> {
        let body = json!({ "animeId": id, "episode": episode, "watched": false, "through": through });
        self.post("/api/watched", body)
    }

    pub fn unmark(&self, id: i64, episode: i64) -> Reply<Marked> {
        let body = json!({ "animeId": id, "episode": episode, "watched": false, "undoable": true });
        self.post("/api/watched", body)
    }

    pub fn undo_unmark(&self, id: i64, episode: i64, kept: &str) -> Reply<Marked> {
        self.within(60).post("/api/watched", json!({ "animeId": id, "episode": episode, "kept": kept }))
    }

    pub fn undo_watched(&self, id: i64, episode: i64, before: &Before) -> Reply<Marked> {
        self.within(60).post("/api/watched", json!({ "animeId": id, "episode": episode, "undo": before }))
    }

    pub fn skips(&self, id: i64, episode: i64, seconds: f64) -> Reply<Skips> {
        let whole = seconds.max(0.).round() as i64;
        let route = Route::to("/api/episode/skips").with("anime", id).with("episode", episode).with("duration", whole);
        self.get(route)
    }

    pub fn mark_skip(&self, id: i64, episode: i64, kind: &str, span: (f64, f64), seconds: f64) -> Reply<SkipMarked> {
        let (start, end) = span;
        let body = json!({
            "animeId": id, "episode": episode, "kind": kind, "start": start, "end": end, "duration": seconds,
        });
        self.post("/api/episode/skips/mark", body)
    }

    pub fn forget_skips(&self, id: i64, episode: i64) -> Reply<()> {
        let body = json!({ "animeId": id, "episode": episode });
        self.post::<super::shows::Done>("/api/episode/skips/forget", body).map(|_| ())
    }

    pub fn vote_skip(&self, id: i64, episode: i64, skip: &Skip, up: bool) -> Reply<()> {
        let body = json!({ "id": skip.id, "up": up, "animeId": id, "episode": episode, "kind": skip.kind });
        self.post::<super::shows::Done>("/api/episode/skips/vote", body).map(|_| ())
    }

    pub fn skip_finder(&self) -> Reply<SkipFinder> {
        self.get("/api/episode/skips/finder")
    }
}
