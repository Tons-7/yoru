use std::io;
use std::sync::Mutex;

use super::Comfort;
use crate::system::{News, Post, post};

static TOLD: Mutex<Option<(Comfort, Option<Post<Comfort>>)>> = Mutex::new(None);

pub struct Follower;

pub fn minimised(_: isize) -> bool {
    false
}

pub fn now() -> Comfort {
    TOLD.lock().ok().and_then(|told| told.as_ref().map(|(comfort, _)| *comfort)).unwrap_or_default()
}

pub fn follow(_: fn() -> Comfort) -> io::Result<(Follower, News<Comfort>)> {
    let (way, news) = post();
    let comfort = now();
    if let Ok(mut told) = TOLD.lock() {
        *told = Some((comfort, Some(way)));
    }
    Ok((Follower, news))
}

pub fn tell(comfort: Comfort) {
    let Ok(mut told) = TOLD.lock() else { return };
    let (before, way) = told.take().unzip();
    let way = way.flatten();
    if let Some(way) = way.as_ref().filter(|_| before != Some(comfort)) {
        way.send(comfort);
    }
    *told = Some((comfort, way));
}
