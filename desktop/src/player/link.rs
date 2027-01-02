use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::rules::watching::open_again;
use crate::server::episodes::Audio;
use crate::server::stream::{Open, Sound, Stream};
use crate::server::watch::{Media, Opened};
use crate::server::watching::{Play, Session};
use crate::server::{Client, Fault, Place, Trouble, owner};

pub const CAPS: &str = "h264-10,h264-444,hevc,hevc-10,av1,av1-10";
const BEAT: u64 = 30;
const NO_CONVERTER: u16 = 503;

pub struct Smaller {
    pub step: String,
    pub voice: Audio,
    pub track: Option<i64>,
    pub at: f64,
}

pub struct Way {
    pub show: i64,
    pub episode: i64,
    pub release: String,
    pub audio: Option<Audio>,
    pub raw: bool,
    pub outside: bool,
    pub asks: bool,
    pub alone: bool,
    pub arrival: &'static str,
    pub ticket: String,
    pub media: Option<Media>,
    pub smaller: Option<Smaller>,
}

pub enum Fail {
    Left,
    Play(Fault),
    Open(Fault),
}

pub enum Opening {
    Outside,
    Asks,
    Original(Opened),
    Converted(Opened, Arc<Stream>),
}

pub type Started = Result<(Session, Opening), Fail>;

pub fn signed(place: &Place) -> String {
    let token = place.token.as_ref().map(|token| format!("Authorization: Bearer {token}\r\n"));
    let device = place.device.as_ref().map(|device| format!("Cookie: yoru_device={device}\r\n"));
    let owner = owner::key_for(&place.base).map(|key| format!("{}: {key}\r\n", owner::HEADER));
    token.into_iter().chain(device).chain(owner).collect()
}

pub fn for_film(place: &Place, url: &str, converted: bool) -> String {
    if converted || owner::key_for(url).is_some() { signed(place) } else { String::new() }
}

pub fn plain_sound() -> Sound {
    let off = || "off".to_string();
    Sound { voice: off(), boost: off(), ..Sound::default() }
}

fn converted(
    yoru: &Client,
    way: &Way,
    smaller: &Smaller,
    source: &str,
    gone: &AtomicBool,
) -> Result<Option<Stream>, Fail> {
    let open = Open {
        anime_id: way.show,
        episode: way.episode,
        source: source.to_string(),
        audio: Some(smaller.voice),
        caps: CAPS.into(),
        quality: smaller.step.clone(),
        sound: Some(plain_sound()),
        track: smaller.track,
        at: smaller.at.max(0.) as i64,
        ..Open::default()
    };
    let mut failed = 0;
    loop {
        if gone.load(Ordering::Acquire) {
            return Err(Fail::Left);
        }
        match yoru.open_stream(&open) {
            Ok(made) if gone.load(Ordering::Acquire) => {
                drop(yoru.close_stream(&made.id));
                return Err(Fail::Left);
            }
            Ok(made) => return Ok(Some(made)),
            Err(fault) => {
                failed += 1;
                let again = open_again(failed).filter(|_| fault.status != NO_CONVERTER);
                let Some(wait) = again.filter(|_| fault.trouble != Trouble::Missing) else {
                    eprintln!("no smaller stream: {fault}");
                    return Ok(None);
                };
                std::thread::sleep(wait);
            }
        }
    }
}

pub fn start(yoru: &Client, way: &Way, gone: &AtomicBool) -> Started {
    let left = || gone.load(Ordering::Acquire);
    if left() {
        return Err(Fail::Left);
    }
    let play = Play {
        anime_id: way.show,
        episode: way.episode,
        info_hash: way.release.clone(),
        external: way.outside,
        allow_raw: way.raw,
        audio: way.audio,
        arrival: way.arrival.to_string(),
        ticket: way.ticket.clone(),
        ..Play::default()
    };
    let session = yoru.play(&play).map_err(|fault| if left() { Fail::Left } else { Fail::Play(fault) })?;
    if left() {
        return Err(Fail::Left);
    }
    if way.outside && session.player != "browser" {
        return Ok((session, Opening::Outside));
    }
    if way.asks && !way.alone {
        return Ok((session, Opening::Asks));
    }
    if let Some(smaller) = &way.smaller
        && let Some(made) = converted(yoru, way, smaller, &session.stream_url, gone)?
    {
        let opened = Opened {
            id: made.id.clone(),
            url: yoru.link(&made.playlist),
            complete: made.complete,
            beat: BEAT,
            ..Opened::default()
        };
        return Ok((session, Opening::Converted(opened, Arc::new(made))));
    }
    let mut failed = 0;
    loop {
        if left() {
            return Err(Fail::Left);
        }
        match yoru.open_watch(way.show, way.episode, &session.stream_url, way.media.as_ref()) {
            Ok(opened) if left() => {
                drop(yoru.close_stream(&opened.id));
                return Err(Fail::Left);
            }
            Ok(opened) if way.asks && !opened.complete => {
                drop(yoru.close_stream(&opened.id));
                return Ok((session, Opening::Asks));
            }
            Ok(opened) => return Ok((session, Opening::Original(opened))),
            Err(fault) => {
                failed += 1;
                let Some(wait) = open_again(failed).filter(|_| fault.trouble != Trouble::Missing) else {
                    return Err(Fail::Open(fault));
                };
                std::thread::sleep(wait);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_signs_what_the_player_reads() {
        assert_eq!(signed(&Place::at("http://127.0.0.1:9")), "");
        let place = Place { token: Some("a".into()), device: Some("b".into()), ..Place::at("http://127.0.0.1:9") };
        assert_eq!(signed(&place), "Authorization: Bearer a\r\nCookie: yoru_device=b\r\n");
    }
}
