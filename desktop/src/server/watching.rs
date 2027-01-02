use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::episodes::Audio;
use super::shows::Done;
use super::{Client, Reply, Route, now_millis};

const PLAY_WAIT: u64 = 1200;
const LOOK_WAIT: u64 = 300;

words! {
    Step {
        Search = "search",
        Files = "files",
        Data = "data",
        Checking = "checking",
        Slow = "slow",
        Start = "start",
    }
}

shapes! {
    Session {
        anime_id: i64,
        episode: i64,
        title: String,
        source: String,
        info_hash: String,
        file_index: i64,
        stream_url: String,
        start_at: f64,
        player: String,
        picked: bool,
        size: i64,
    }

    Stage { step: Step, release: String, peers: i64, bytes: i64, asked: bool }

    LookedAgain {
        ready: bool,
        error: String,
        not_out: bool,
        unaired: bool,
        raw_available: bool,
        raw_title: String,
    }

    Asking { anime_id: i64, episode: i64, title: String }

    Outside {
        anime_id: i64,
        episode: i64,
        title: String,
        failed: String,
        running: bool,
        next: bool,
        shown: bool,
        still_watching: Option<Asking>,
    }

    Saved { saved: bool, watched: bool }

    SavedReady { ready: bool, downloading: bool }

    SavedPlace { position: Option<f64>, ago: i64 }

    CaughtUp { saved: i64, watched: Vec<Offline>, failed: Vec<Offline> }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Play {
    pub anime_id: i64,
    pub episode: i64,
    pub season: i64,
    pub info_hash: String,
    pub external: bool,
    pub allow_raw: bool,
    pub keep: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub audio: Option<Audio>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arrival: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ticket: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct At {
    pub anime_id: i64,
    pub episode: i64,
    pub position: f64,
    pub duration: f64,
    pub played: f64,
    pub paused: bool,
    #[serde(rename = "final")]
    pub last: bool,
    pub still: bool,
    pub friends: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Offline {
    pub anime_id: i64,
    pub episode: i64,
    pub position: f64,
    pub duration: f64,
    pub played: f64,
    pub ending: f64,
    pub at: i64,
}

fn episode(id: i64, episode: i64) -> Value {
    json!({ "animeId": id, "episode": episode })
}

impl Client {
    pub fn play(&self, play: &Play) -> Reply<Session> {
        self.within(PLAY_WAIT).post("/api/play", json!(play))
    }

    pub fn leave_play(&self, ticket: &str) -> Reply<()> {
        self.within(10).post::<Done>("/api/play/left", json!({ "ticket": ticket })).map(|_| ())
    }

    pub fn play_automatic(&self, id: i64, ep: i64) -> Reply<()> {
        self.post::<Done>("/api/play/automatic", episode(id, ep)).map(|_| ())
    }

    pub fn play_stage(&self, id: i64, ep: i64) -> Reply<Stage> {
        self.within(10).once().get(Route::to("/api/play/stage").with("id", id).with("episode", ep))
    }

    pub fn look_again(&self, id: i64, ep: i64, audio: Option<Audio>) -> Reply<LookedAgain> {
        let route = Route::to("/api/play/again").with("id", id).with("episode", ep).maybe("audio", audio);
        self.within(LOOK_WAIT).once().get(route)
    }

    pub fn stop(&self, id: i64, ep: i64) -> Reply<()> {
        self.post::<Done>("/api/stop", episode(id, ep)).map(|_| ())
    }

    pub fn outside_player(&self) -> Reply<Outside> {
        self.within(10).get("/api/player/external")
    }

    pub fn report_place(&self, at: &At) -> Reply<Saved> {
        self.within(15).post("/api/progress", json!(at))
    }

    pub fn prepare(&self, id: i64, ep: i64, season: i64) -> Reply<bool> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            preparing: bool,
        }
        let mut body = episode(id, ep);
        body["season"] = season.into();
        Ok(self.post::<Told>("/api/prepare", body)?.preparing)
    }

    pub fn player_note(&self, id: i64, ep: i64, event: &str, detail: Value) -> Reply<()> {
        let mut body = episode(id, ep);
        body["event"] = event.into();
        body["detail"] = detail;
        self.post::<Done>("/api/playback/note", body).map(|_| ())
    }

    pub fn saved_ready(&self, id: i64, ep: i64) -> Reply<SavedReady> {
        self.get(Route::to("/api/saved/ready").with("anime", id).with("episode", ep))
    }

    pub fn saved_place(&self, id: i64, ep: i64) -> Reply<SavedPlace> {
        self.get(Route::to("/api/saved/place").with("anime", id).with("episode", ep))
    }

    pub fn catch_up(&self, items: &[Offline]) -> Reply<CaughtUp> {
        self.within(60).post("/api/saved/progress", json!({ "now": now_millis(), "items": items }))
    }
}
