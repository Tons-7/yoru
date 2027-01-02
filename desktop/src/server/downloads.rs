use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::json;

use super::library::Pick;
use super::shows::Done;
use super::{Client, Items, Reply, Route};

const PAUSE_WORTH_ASKING: i64 = 60_000;

words! {
    QueueState { Pending = "pending", Active = "active", Paused = "paused", Failed = "failed" }

    Shift {
        Up = "up",
        Down = "down",
        Top = "top",
        Bottom = "bottom",
        Before = "before",
        After = "after",
        Pause = "pause",
        Resume = "resume",
    }

    Remove { Never = "off", Now = "now", KeepTwo = "keep2" }
}

shapes! {
    Part {
        anime_id: i64,
        title: String,
        cover: Option<String>,
        ep_key: String,
        also: Vec<String>,
        file_index: i64,
        size: i64,
        done: i64,
        complete: bool,
        kept: bool,
        pinned: bool,
        paused: bool,
        readied_until: i64,
    }

    Download {
        info_hash: String,
        name: String,
        title: String,
        cover: Option<String>,
        anime_id: i64,
        episode: String,
        episodes: Vec<String>,
        total_bytes: i64,
        bytes_on_disk: i64,
        percent: f64,
        pinned: bool,
        kept: bool,
        readied_until: i64,
        state: String,
        paused: bool,
        checking: bool,
        mbps: f64,
        peers: i64,
        warning: String,
        free_bytes: Option<i64>,
        drive: String,
        group: String,
        resolution: String,
        codec: String,
        bit_depth: i64,
        files: i64,
        waiting: bool,
        lead: Option<i64>,
        parts: Vec<Part>,
    }

    Engine { adapter: String }

    Downloads { items: Vec<Download>, count: i64, engine: Option<Engine> }

    Queued {
        anime_id: i64,
        ep_key: String,
        episode: i64,
        season: i64,
        state: QueueState,
        error: Option<String>,
        title: String,
        cover: Option<String>,
        info_hash: String,
        release: String,
        found: String,
        attempts: i64,
        retry_at: i64,
    }

    Short { free_bytes: i64, drive: String, need_bytes: i64 }

    Later {
        anime_id: i64,
        season: i64,
        episodes: Vec<i64>,
        start_at: i64,
        title: String,
        cover: Option<String>,
        film: bool,
        chosen: Vec<Chosen>,
    }

    Chosen { episode: i64, info_hash: String, release: String }

    Queue {
        items: Vec<Queued>,
        later: Vec<Later>,
        waiting: BTreeMap<String, i64>,
        paused: bool,
        watching: bool,
        mobile: bool,
        short: Option<Short>,
    }

    Taken { info_hash: String }

    Freed { removed: String, freed_bytes: i64 }

    Cleared { removed: i64, freed_bytes: i64, failed: i64 }

    Held { paused: bool, in_line: bool }

    Kept { info_hash: String, kept: bool, file_index: i64 }

    Inside { file_index: i64, ep_key: String, kept: bool, complete: bool }

    Better {
        anime_id: i64,
        title: String,
        cover: Option<String>,
        kept: String,
        episodes: Vec<String>,
        size: i64,
        kept_size: i64,
        info_hash: String,
        group: String,
        resolution: String,
        source: String,
        dual_audio: bool,
        url: String,
        release: String,
    }

    Cache {
        bytes: i64,
        budget: i64,
        files: i64,
        pinned: i64,
        kept: i64,
        kept_bytes: i64,
        free_bytes: Option<i64>,
        total_bytes: Option<i64>,
        drive: String,
        away: bool,
    }

    Orphan { name: String, bytes: i64 }

    Orphans { files: Vec<Orphan>, removed: i64, freed_bytes: i64, kept: Vec<String> }

    Full { full: bool, free_bytes: i64, drive: String, watched: i64, bytes: i64 }

    Going { episodes: i64, bytes: i64 }

    Stay { kept: i64, kept_stay: bool }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Whole(&'a str),
    File(&'a str, i64),
}

impl Piece<'_> {
    fn path(self, act: &str) -> String {
        let end = if act.is_empty() { String::new() } else { format!("/{act}") };
        match self {
            Self::Whole(hash) => format!("/api/downloads/{hash}{end}"),
            Self::File(hash, file) => format!("/api/downloads/{hash}/files/{file}{end}"),
        }
    }
}

impl Downloads {
    pub fn finished(&self) -> BTreeSet<String> {
        let mut done = BTreeSet::new();
        for item in &self.items {
            if item.percent >= 100. {
                done.insert(item.info_hash.clone());
            }
            let parts = item.parts.iter().filter(|part| part.complete);
            done.extend(parts.map(|part| format!("{}:{}", item.info_hash, part.file_index)));
        }
        done
    }

    pub fn busy(&self) -> bool {
        self.engine.is_some() || self.items.iter().any(|item| !item.paused && item.percent < 100.)
    }
}

impl Queue {
    pub fn busy(&self, now: i64) -> bool {
        let soon = |item: &Queued| {
            !matches!(item.state, QueueState::Failed | QueueState::Paused) && item.retry_at <= now + PAUSE_WORTH_ASKING
        };
        !self.paused && self.items.iter().any(soon)
    }
}

#[derive(Deserialize)]
pub struct Counted {
    #[serde(default)]
    pub queued: i64,
    #[serde(default)]
    pub added: Vec<i64>,
}

impl Client {
    pub fn downloads(&self) -> Reply<Downloads> {
        self.get("/api/downloads")
    }

    pub fn queue(&self) -> Reply<Queue> {
        self.get("/api/download/queue")
    }

    pub fn download(&self, id: i64, episode: i64, season: i64) -> Reply<()> {
        let body = json!({ "animeId": id, "episode": episode, "season": season });
        self.post::<Done>("/api/download", body).map(|_| ())
    }

    pub fn download_episodes(&self, id: i64, season: i64, episodes: &[i64]) -> Reply<i64> {
        Ok(self.queue_episodes(id, season, episodes)?.queued)
    }

    pub fn queue_episodes(&self, id: i64, season: i64, episodes: &[i64]) -> Reply<Counted> {
        let body = json!({ "animeId": id, "season": season, "episodes": episodes });
        self.post("/api/download/episodes", body)
    }

    pub fn plan_downloads(&self, id: i64, season: i64, episodes: &[i64], at: i64) -> Reply<usize> {
        self.plan_chosen(id, season, episodes, at, &[])
    }

    pub fn plan_chosen(&self, id: i64, season: i64, episodes: &[i64], at: i64, chosen: &[Chosen]) -> Reply<usize> {
        #[derive(serde::Deserialize)]
        struct Told {
            planned: usize,
        }
        let chosen: Vec<_> = chosen
            .iter()
            .map(|one| json!({ "episode": one.episode, "infoHash": one.info_hash, "release": one.release }))
            .collect();
        let body = json!({ "animeId": id, "season": season, "episodes": episodes, "startAt": at, "chosen": chosen });
        self.post::<Told>("/api/download/later", body).map(|told| told.planned)
    }

    pub fn drop_planned(&self, id: i64, episodes: &[i64]) -> Reply<()> {
        let route = episodes.iter().fold(Route::to(format!("/api/download/later/{id}")), |r, ep| r.with("episode", ep));
        self.delete::<Done>(route).map(|_| ())
    }

    pub fn download_release(&self, ask: &TakeRelease) -> Reply<Taken> {
        let body = json!({
            "animeId": ask.anime_id, "episode": ask.episode, "season": ask.season,
            "infoHash": ask.info_hash, "title": ask.title, "inLine": ask.in_line,
        });
        self.within(180).post("/api/download/release", body)
    }

    pub fn cancel_queued(&self, id: i64, episodes: &[i64]) -> Reply<i64> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            cancelled: i64,
        }
        let route = episodes.iter().fold(Route::to(format!("/api/download/all/{id}")), |r, ep| r.with("episode", ep));
        Ok(self.within(60).delete::<Told>(route)?.cancelled)
    }

    pub fn queue_now(&self, id: i64, ep_key: &str) -> Reply<bool> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            moved: bool,
        }
        Ok(self.within(60).post::<Told>("/api/download/queue/now", json!({ "animeId": id, "epKey": ep_key }))?.moved)
    }

    pub fn pause_queue(&self, paused: bool) -> Reply<bool> {
        let path = if paused { "/api/download/queue/pause" } else { "/api/download/queue/resume" };
        Ok(self.within(60).poke::<Held>(path)?.paused)
    }

    pub fn download_while_watching(&self) -> Reply<()> {
        self.poke::<Done>("/api/download/queue/proceed").map(|_| ())
    }

    pub fn arrange_queued(&self, id: i64, ep_key: &str, shift: Shift, near: Option<(i64, &str)>) -> Reply<bool> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            done: bool,
        }
        let mut body = json!({ "animeId": id, "epKey": ep_key, "action": shift });
        if let Some((id, ep_key)) = near {
            body["target"] = json!({ "animeId": id, "epKey": ep_key });
        }
        Ok(self.within(60).post::<Told>("/api/download/queue/arrange", body)?.done)
    }

    pub fn remove_download(&self, what: Piece) -> Reply<Freed> {
        self.within(120).delete(what.path(""))
    }

    pub fn pause_download(&self, what: Piece) -> Reply<Held> {
        self.within(60).poke(what.path("pause"))
    }

    pub fn resume_download(&self, what: Piece) -> Reply<Held> {
        self.within(60).poke(what.path("resume"))
    }

    pub fn keep_download(&self, what: Piece, keep: bool) -> Reply<Kept> {
        self.poke(what.path(if keep { "keep" } else { "unkeep" }))
    }

    pub fn download_files(&self, hash: &str) -> Reply<Vec<Inside>> {
        Ok(self.get::<Items<Inside>>(format!("/api/downloads/{hash}/files"))?.items)
    }

    pub fn reveal_download(&self, hash: &str) -> Reply<()> {
        self.poke::<Done>(format!("/api/downloads/{hash}/reveal")).map(|_| ())
    }

    pub fn clear_downloads(&self, only_finished: bool) -> Reply<Cleared> {
        let scope = if only_finished { "completed" } else { "all" };
        self.within(900).poke(Route::to("/api/downloads/clear").with("scope", scope))
    }

    pub fn better_copies(&self, id: i64) -> Reply<Vec<Better>> {
        Ok(self.within(60).get::<Items<Better>>(Route::to("/api/better-copies").number("anime", id))?.items)
    }

    pub fn take_better_copy(&self, copy: &Better) -> Reply<i64> {
        let body = json!({ "infoHash": copy.info_hash, "episodes": copy.episodes });
        Ok(self.within(120).post::<Counted>(format!("/api/better-copies/{}/replace", copy.anime_id), body)?.queued)
    }

    pub fn dismiss_better_copy(&self, copy: &Better) -> Reply<()> {
        let route = format!("/api/better-copies/{}/dismiss", copy.anime_id);
        self.post::<Done>(route, json!({ "infoHash": copy.info_hash })).map(|_| ())
    }

    pub fn cache(&self) -> Reply<Cache> {
        self.get("/api/cache")
    }

    pub fn orphans(&self) -> Reply<Orphans> {
        self.within(120).get("/api/cache/orphans")
    }

    pub fn remove_orphans(&self, names: &[String]) -> Reply<Orphans> {
        self.within(300).post("/api/cache/orphans", json!({ "names": names }))
    }

    pub fn drive_full(&self, id: i64) -> Reply<Full> {
        self.get(Route::to("/api/cache/full").number("id", id))
    }

    pub fn make_room(&self, id: i64) -> Reply<i64> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            removed: i64,
        }
        Ok(self.within(300).post::<Told>("/api/cache/room", json!({ "animeId": id }))?.removed)
    }

    pub fn over_budget(&self, budget: i64) -> Reply<Going> {
        self.get(Route::to("/api/cache/over").with("budget", budget))
    }

    pub fn watched_to_go(&self, mode: Remove) -> Reply<Going> {
        self.get(Route::to("/api/cache/watched").with("mode", mode))
    }

    pub fn keep_watched(&self, mode: Remove) -> Reply<Stay> {
        self.within(120).post("/api/cache/watched/keep", json!({ "mode": mode }))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakeRelease {
    pub anime_id: i64,
    pub episode: i64,
    pub season: i64,
    pub info_hash: String,
    pub title: String,
    pub in_line: bool,
}

impl TakeRelease {
    pub fn of(pick: Pick, info_hash: &str, title: &str) -> Self {
        let Pick { anime_id, episode } = pick;
        Self { anime_id, episode, info_hash: info_hash.into(), title: title.into(), ..Self::default() }
    }
}
