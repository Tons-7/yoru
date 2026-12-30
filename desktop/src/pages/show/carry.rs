use std::time::{Duration, Instant};

use gpui::{App, Global, Window, WindowId};

const FRESH: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Carried {
    pub page: f32,
    pub row: Option<f32>,
    pub rail: f32,
    pub open: bool,
}

struct Under {
    window: WindowId,
    show: i64,
    at: Instant,
    what: Carried,
}

#[derive(Default)]
struct Hands(Option<Under>);

impl Global for Hands {}

pub fn give(show: i64, what: Carried, window: &Window, cx: &mut App) {
    let window = window.window_handle().window_id();
    cx.default_global::<Hands>().0 = Some(Under { window, show, at: Instant::now(), what });
}

pub fn waits(show: i64, window: &Window, cx: &App) -> bool {
    let here = window.window_handle().window_id();
    let under = cx.try_global::<Hands>().and_then(|hands| hands.0.as_ref());
    under.is_some_and(|under| under.show == show && under.window == here && under.at.elapsed() < FRESH)
}

pub fn take(show: i64, window: &Window, cx: &mut App) -> Option<Carried> {
    let here = window.window_handle().window_id();
    let under = cx.default_global::<Hands>().0.take()?;
    (under.show == show && under.window == here && under.at.elapsed() < FRESH).then_some(under.what)
}
