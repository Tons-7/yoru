use serde::Serialize;
use serde_json::json;

use super::shows::Done;
use super::stream::Subtitle;
use super::{Client, Place, Reply};

pub use super::devices::PairState;

shapes! {
    Opened {
        id: String,
        url: String,
        path: String,
        complete: bool,
        episodes: Vec<i64>,
        beat: u64,
        subtitles: Vec<Subtitle>,
        fonts_url: String,
    }

    Ask { code: String, secret: String, name: String, seconds: i64, host_only: bool }

    Pairing { status: PairState, token: String, device: String }

    Piece { from: i64, to: i64 }

    Arrived { complete: bool, ranges: Vec<(f64, f64)>, bytes: Vec<Piece>, length: i64 }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Chapter {
    pub title: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub duration: f64,
    pub width: i64,
    pub height: i64,
    pub pixel_shape: f64,
    pub transfer: String,
    pub chapters: Vec<Chapter>,
}

impl Pairing {
    pub fn place(&self, base: &str) -> Place {
        Place::paired(base, &self.token, &self.device)
    }
}

impl Client {
    pub fn open_watch(&self, id: i64, episode: i64, source: &str, media: Option<&Media>) -> Reply<Opened> {
        let mut body = json!({ "animeId": id, "episode": episode, "source": source });
        if let Some(media) = media {
            body["media"] = json!(media);
        }
        self.within(60).post("/api/watch/open", body)
    }

    pub fn describe_watch(&self, id: &str, media: &Media) -> Reply<()> {
        self.put::<Done>(format!("/api/watch/{id}/media"), json!(media)).map(|_| ())
    }

    pub fn watch_arrived(&self, id: &str) -> Reply<Arrived> {
        self.within(10).once().get(format!("/api/stream/{id}/loaded"))
    }

    pub fn ask_to_pair(&self) -> Reply<Ask> {
        self.poke("/api/pair/ask")
    }

    pub fn pairing(&self, secret: &str) -> Reply<Pairing> {
        let place = Place { token: Some(secret.to_string()), ..self.place().clone() };
        Client::new(place).within(10).once().get("/api/pair/wait")
    }
}
