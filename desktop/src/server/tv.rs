use serde::Serialize;
use serde_json::json;

use super::stream::Track;
use super::{Client, Reply};

const LIST_WAIT: u64 = 20;
const ASK_WAIT: u64 = 20;

pub const AIRPLAY: &str = "airplay";

words! {
    Phase {
        Connecting = "connecting",
        Loading = "loading",
        Playing = "playing",
        Paused = "paused",
        Ended = "ended",
        Left = "left",
        Failed = "failed",
    }
}

impl Phase {
    pub fn over(self) -> bool {
        matches!(self, Self::Ended | Self::Left | Self::Failed)
    }

    pub fn opens(self) -> bool {
        matches!(self, Self::Connecting | Self::Loading)
    }

    pub fn lives(self) -> bool {
        self != Self::Other && !self.over()
    }
}

shapes! {
    Tv {
        id: String,
        name: String,
        model: String,
        phase: Phase,
        anime_id: i64,
        episode: i64,
        title: String,
        at: f64,
        length: f64,
        volume: f64,
        problem: String,
        original: bool,
        growing: bool,
        cannot: String,
        sounds: Vec<Track>,
        words: Vec<Track>,
        sound: Option<i64>,
        word: Option<i64>,
        delay: f64,
    }

    Tvs { reachable: bool, tvs: Vec<Tv> }

    Order { what: String, to: f64 }

    Orders { key: String, url: String, at: f64, orders: Vec<Order>, over: bool }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Word {
    pub key: String,
    pub phase: Phase,
    pub at: f64,
    pub length: f64,
    pub volume: f64,
    pub problem: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayOnTv {
    pub anime_id: i64,
    pub episode: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
    pub sub: String,
    pub look: String,
    pub scale: f64,
    pub next: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Play,
    Pause,
    Seek(f64),
    Volume(f64),
    Stop,
}

impl Do {
    fn told(self) -> (&'static str, f64) {
        match self {
            Self::Play => ("play", 0.),
            Self::Pause => ("pause", 0.),
            Self::Seek(to) => ("seek", to),
            Self::Volume(to) => ("volume", to),
            Self::Stop => ("stop", 0.),
        }
    }

    pub fn replaces(self, earlier: Self) -> bool {
        let kind = |one: Self| match one {
            Self::Play | Self::Pause => 0,
            Self::Seek(_) => 1,
            Self::Volume(_) => 2,
            Self::Stop => 3,
        };
        self == Self::Stop || kind(self) == kind(earlier)
    }
}

impl Client {
    pub fn tvs(&self) -> Reply<Tvs> {
        self.within(LIST_WAIT).once().get("/api/tv")
    }

    pub fn tv_now(&self, tv: &str) -> Reply<Tv> {
        self.within(5).once().get(format!("/api/tv/{tv}"))
    }

    pub fn play_on_tv(&self, tv: &str, play: &PlayOnTv) -> Reply<Tv> {
        self.within(ASK_WAIT).once().post(format!("/api/tv/{tv}/play"), json!(play))
    }

    pub fn tell_airplay(&self, word: &Word) -> Reply<Orders> {
        self.within(5).once().post("/api/tv/airplay/told", json!(word))
    }

    pub fn drive_tv(&self, tv: &str, what: Do) -> Reply<Tv> {
        let (what, to) = what.told();
        self.within(ASK_WAIT).once().post(format!("/api/tv/{tv}/do"), json!({ "what": what, "to": to }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_wish_of_a_kind_counts() {
        assert!(Do::Seek(5.).replaces(Do::Seek(1.)));
        assert!(Do::Pause.replaces(Do::Play));
        assert!(!Do::Volume(0.4).replaces(Do::Seek(1.)));
        assert!(Do::Stop.replaces(Do::Volume(0.4)));
    }

    #[test]
    fn the_place_is_left_to_yoru_when_none_is_known() {
        let told = json!(PlayOnTv { anime_id: 7, episode: 2, next: true, ..PlayOnTv::default() });
        assert_eq!(told["animeId"], 7);
        assert!(["at", "length", "track", "sound", "delay"].iter().all(|name| told.get(name).is_none()));
        assert_eq!(json!(PlayOnTv { at: Some(4.), ..PlayOnTv::default() })["at"], 4.);
    }

    #[test]
    fn phases_know_whether_the_tv_is_busy() {
        assert!(Phase::Loading.lives() && Phase::Loading.opens());
        assert!(Phase::Left.over() && !Phase::Left.lives());
        assert!(!Phase::Other.lives() && !Phase::Other.over());
    }
}
