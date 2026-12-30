use serde::Deserialize;
use serde_json::json;

use super::episodes::Audio;
use super::shows::Done;
use super::{Client, Raw, Reply, Route};

shapes! {
    Track {
        index: i64,
        kind: String,
        codec: String,
        profile: String,
        bit_depth: i64,
        width: i64,
        height: i64,
        channels: i64,
        language: String,
        title: String,
        default: bool,
        forced: bool,
        transfer: String,
        field_order: String,
        dv_profile: i64,
        fps: f64,
    }

    Sound { voice: String, night: bool, headphones: bool, mono: bool, boost: String }

    Plan {
        video_copy: bool,
        audio_copy: bool,
        video_codec: String,
        audio_codec: String,
        channels: i64,
        for_device: bool,
        tone_map: bool,
        deinterlace: bool,
        soften: bool,
        height: i64,
        max_rate: i64,
        sound: Sound,
        reason: String,
    }

    Subtitle {
        index: i64,
        language: String,
        title: String,
        codec: String,
        default: bool,
        forced: bool,
        url: String,
        pictures: bool,
    }

    Stream {
        id: String,
        key: String,
        playlist: String,
        duration: f64,
        plan: Plan,
        video: Option<Track>,
        audio: Vec<Track>,
        audio_track: i64,
        sound: Sound,
        complete: bool,
        airplay: String,
        subtitles: Vec<Subtitle>,
        fonts: Vec<String>,
        fonts_url: String,
        image_subtitles: bool,
        unshown_subtitles: Vec<String>,
    }

    Health {
        mbps: f64,
        needed: f64,
        peers: i64,
        complete: bool,
        slow: bool,
        speed: f64,
        percent: f64,
        plan: Plan,
    }

    Loaded { complete: bool, ranges: Vec<(f64, f64)> }

    Sheet {
        ready: bool,
        interval: f64,
        columns: i64,
        rows: i64,
        count: i64,
        width: i64,
        height: i64,
        partial: bool,
        have: String,
        version: i64,
        working: bool,
    }

    Font { name: String, url: String }

    Fonts { ready: bool, extracting: bool, fonts: Vec<Font> }

    Jimaku { index: i64, name: String, url: String }

    AudioSet { audio_track: i64, changed: bool }

    SoundSet { sound: Sound, changed: bool }

    OwnSubtitle { name: String, ass: String }

    CastTrack { index: i64, language: String, title: String, url: String }

    CastNext {
        key: String,
        url: String,
        title: String,
        subtitle: String,
        artwork: String,
        subtitles: Vec<CastTrack>,
    }

    Cast { url: String, subtitles: Vec<CastTrack>, burned: bool, note: String, queue: Vec<CastNext> }

    OutsideLink { url: String, name: String, expires: String }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Open {
    pub anime_id: i64,
    pub episode: i64,
    pub source: String,
    pub audio: Option<Audio>,
    pub caps: String,
    pub quality: String,
    pub again: String,
    pub sound: Option<Sound>,
    pub track: Option<i64>,
    pub at: i64,
    pub keep: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CastAsk {
    pub burn: Option<i64>,
    pub subtitle: String,
    pub delay: f64,
}

fn heard(route: Route, sound: &Sound) -> Route {
    route
        .text("voice", &sound.voice)
        .text("boost", &sound.boost)
        .with("night", sound.night)
        .with("headphones", sound.headphones)
        .with("mono", sound.mono)
}

impl Client {
    pub fn open_stream(&self, open: &Open) -> Reply<Stream> {
        let route = Route::to("/api/stream/open")
            .with("id", open.anime_id)
            .with("episode", open.episode)
            .with("source", &open.source)
            .maybe("audio", open.audio)
            .text("caps", &open.caps)
            .text("quality", &open.quality)
            .text("again", &open.again)
            .maybe("track", open.track)
            .number("at", open.at)
            .flag("keep", open.keep, "1");
        let route = match &open.sound {
            Some(sound) => heard(route, sound),
            None => route,
        };
        self.within(180).poke(route)
    }

    pub fn close_stream(&self, id: &str) -> Reply<bool> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            closed: bool,
        }
        Ok(self.delete::<Told>(format!("/api/stream/{id}"))?.closed)
    }

    pub fn stream_health(&self, id: &str) -> Reply<Health> {
        self.within(10).once().get(format!("/api/stream/{id}/health"))
    }

    pub fn stream_loaded(&self, id: &str) -> Reply<Loaded> {
        self.within(10).once().get(format!("/api/stream/{id}/loaded"))
    }

    pub fn thumbnails(&self, id: &str) -> Reply<Sheet> {
        self.once().get(format!("/api/stream/{id}/thumbnails"))
    }

    pub fn thumbnail_sheet(&self, id: &str, version: i64) -> Reply<Raw> {
        self.raw(Route::to(format!("/api/stream/{id}/thumbs.jpg")).with("v", version).as_ref())
    }

    pub fn fonts(&self, id: &str) -> Reply<Fonts> {
        self.get(format!("/api/stream/{id}/fonts"))
    }

    pub fn jimaku_files(&self, id: &str) -> Reply<Vec<Jimaku>> {
        #[derive(Deserialize)]
        struct Told {
            #[serde(default)]
            files: Vec<Jimaku>,
        }
        Ok(self.within(60).once().get::<Told>(format!("/api/stream/{id}/jimaku"))?.files)
    }

    pub fn set_audio_track(&self, id: &str, track: i64) -> Reply<AudioSet> {
        self.poke(Route::to(format!("/api/stream/{id}/audio")).with("track", track))
    }

    pub fn set_sound(&self, id: &str, sound: &Sound) -> Reply<SoundSet> {
        self.poke(heard(Route::to(format!("/api/stream/{id}/sound")), sound))
    }

    pub fn own_subtitle(&self, id: i64, episode: i64) -> Reply<Option<OwnSubtitle>> {
        let kept: OwnSubtitle = self.get(format!("/api/own-subtitle/{id}/{episode}"))?;
        Ok((!kept.ass.is_empty()).then_some(kept))
    }

    pub fn keep_own_subtitle(&self, id: i64, episode: i64, name: &str, ass: &str) -> Reply<()> {
        let body = json!({ "name": name, "ass": ass });
        self.within(120).put::<Done>(format!("/api/own-subtitle/{id}/{episode}"), body).map(|_| ())
    }

    pub fn remove_own_subtitle(&self, id: i64, episode: i64) -> Reply<()> {
        self.delete::<Done>(format!("/api/own-subtitle/{id}/{episode}")).map(|_| ())
    }

    pub fn cast(&self, id: &str, ask: &CastAsk) -> Reply<Cast> {
        let route = Route::to(format!("/api/stream/{id}/cast"))
            .maybe("burn", ask.burn)
            .with("delay", ask.delay)
            .text("sub", &ask.subtitle);
        self.within(120).poke(route)
    }

    pub fn tv_holds(&self, id: &str, on: bool) -> Reply<()> {
        self.post::<Done>(format!("/api/stream/{id}/tv"), json!({ "on": on })).map(|_| ())
    }

    pub fn outside_link(&self, source: &str) -> Reply<OutsideLink> {
        self.post("/api/stream/external", json!({ "source": source }))
    }
}
