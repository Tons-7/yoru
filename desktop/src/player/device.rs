use std::collections::BTreeMap;
use std::time::Duration;

use gpui::{App, Global, Task};

use crate::pages::settings::own;

const SPEEDS: [f64; 5] = [0.75, 1., 1.25, 1.5, 2.];
const SOON: Duration = Duration::from_millis(400);

const VOLUME: &str = "yoru.player.volume";
const MUTED: &str = "yoru.player.muted";
const RATE: &str = "yoru.player.rate";
const SUBTITLE_SIZE: &str = "yoru.player.subScale";
const CORNER: &str = "yoru.mini.corner";
const SMALL_WIDE: &str = "yoru.mini.width";
const FULL: &str = "yoru.player.full";
const OWN_WINDOW: &str = "yoru.player.window";
const PANEL: &str = "yoru.player.panel";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

impl Corner {
    pub const ALL: [Self; 4] = [Self::TopLeft, Self::TopRight, Self::BottomLeft, Self::BottomRight];

    pub fn word(self) -> &'static str {
        match self {
            Self::TopLeft => "tl",
            Self::TopRight => "tr",
            Self::BottomLeft => "bl",
            Self::BottomRight => "br",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::TopLeft => "Top left",
            Self::TopRight => "Top right",
            Self::BottomLeft => "Bottom left",
            Self::BottomRight => "Bottom right",
        }
    }

    pub fn top(self) -> bool {
        matches!(self, Self::TopLeft | Self::TopRight)
    }

    pub fn left(self) -> bool {
        matches!(self, Self::TopLeft | Self::BottomLeft)
    }

    pub fn near(across: f32, down: f32) -> Self {
        match (down < 0.5, across < 0.5) {
            (true, true) => Self::TopLeft,
            (true, false) => Self::TopRight,
            (false, true) => Self::BottomLeft,
            (false, false) => Self::BottomRight,
        }
    }
}

#[derive(Default)]
struct Soon {
    kept: BTreeMap<String, String>,
    saving: Option<Task<()>>,
}

impl Global for Soon {}

pub struct Device<'a>(Box<dyn Fn(&str) -> String + 'a>);

pub fn of(cx: &App) -> Device<'_> {
    Device(Box::new(move |key| {
        let soon = cx.try_global::<Soon>().and_then(|soon| soon.kept.get(key).cloned());
        soon.unwrap_or_else(|| own::get(key, cx))
    }))
}

pub fn sound(cx: &App) -> (f32, bool, f64) {
    let device = of(cx);
    (device.volume(), device.muted(), device.rate())
}

impl Device<'_> {
    pub fn word(&self, key: &str) -> String {
        (self.0)(key)
    }

    fn number(&self, key: &str, usual: f64, least: f64, most: f64) -> f64 {
        let told = self.word(key).parse::<f64>().ok().filter(|number| number.is_finite());
        told.map_or(usual, |number| number.clamp(least, most))
    }

    pub fn volume(&self) -> f32 {
        self.number(VOLUME, 1., 0., 1.) as f32
    }

    pub fn muted(&self) -> bool {
        self.word(MUTED) == "true"
    }

    pub fn rate(&self) -> f64 {
        let asked = self.number(RATE, 1., 0.25, 4.);
        SPEEDS.into_iter().find(|speed| (speed - asked).abs() < 0.01).unwrap_or(1.)
    }

    pub fn subtitle_size(&self) -> f64 {
        self.number(SUBTITLE_SIZE, 1., 0.5, 2.)
    }

    pub fn corner(&self) -> Corner {
        Corner::ALL.into_iter().find(|corner| corner.word() == self.word(CORNER)).unwrap_or_default()
    }

    pub fn small_wide(&self) -> Option<f32> {
        self.word(SMALL_WIDE).parse::<f32>().ok().filter(|wide| wide.is_finite() && *wide > 0.)
    }

    pub fn opens_full(&self) -> bool {
        self.word(own::PLAYER_LEFT) != "false" && self.word(FULL) == "true"
    }

    pub fn panel_open(&self) -> bool {
        self.word(PANEL) == "true"
    }

    pub fn own_window(&self) -> Option<[f32; 3]> {
        let word = self.word(OWN_WINDOW);
        let mut numbers = word.split(',').map(|number| number.parse::<f32>().ok().filter(|number| number.is_finite()));
        let read = [numbers.next()??, numbers.next()??, numbers.next()??];
        numbers.next().is_none().then_some(read)
    }
}

pub fn start(cx: &mut App) {
    own::install(cx);
    cx.on_app_quit(|cx| {
        save(cx);
        async {}
    })
    .detach();
}

fn store(key: &str, value: &str, cx: &mut App) {
    if let Err(why) = own::set(key, value, cx) {
        eprintln!("keeping {key} on {}: {why}", here!());
    }
}

fn save(cx: &mut App) {
    let soon = std::mem::take(&mut cx.default_global::<Soon>().kept);
    for (key, value) in soon {
        store(&key, &value, cx);
    }
}

pub fn keep(key: &str, value: impl ToString, cx: &mut App) {
    cx.default_global::<Soon>().kept.remove(key);
    store(key, &value.to_string(), cx);
}

fn keep_soon(key: &str, value: impl ToString, cx: &mut App) {
    let saving = cx.spawn(async move |cx| {
        cx.background_executor().timer(SOON).await;
        cx.update(save);
    });
    let soon = cx.default_global::<Soon>();
    soon.kept.insert(key.to_string(), value.to_string());
    soon.saving = Some(saving);
}

pub fn keep_volume(volume: f32, muted: bool, cx: &mut App) {
    keep_soon(VOLUME, volume, cx);
    keep_soon(MUTED, muted, cx);
}

pub fn keep_corner(corner: Corner, cx: &mut App) {
    keep(CORNER, corner.word(), cx);
}

pub fn keep_small_wide(wide: f32, cx: &mut App) {
    keep(SMALL_WIDE, wide.round(), cx);
}

pub fn keep_full(full: bool, cx: &mut App) {
    keep(FULL, full, cx);
}

pub fn keep_panel(open: bool, cx: &mut App) {
    keep(PANEL, open, cx);
}

pub fn keep_own_window([left, top, width]: [f32; 3], cx: &mut App) {
    keep_soon(OWN_WINDOW, format!("{left},{top},{width}"), cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(kept: &'static [(&'static str, &'static str)]) -> Device<'static> {
        Device(Box::new(move |key| {
            kept.iter().find(|(known, _)| *known == key).map(|(_, value)| value.to_string()).unwrap_or_default()
        }))
    }

    #[test]
    fn nothing_kept_gives_the_defaults() {
        let device = device(&[]);
        assert_eq!((device.volume(), device.muted(), device.rate()), (1., false, 1.));
        assert_eq!((device.subtitle_size(), device.corner()), (1., Corner::BottomRight));
        assert!(!device.opens_full() && device.own_window().is_none());
    }

    #[test]
    fn silly_values_are_put_right() {
        let silly = device(&[(VOLUME, "7"), (RATE, "1.3"), (SUBTITLE_SIZE, "NaN"), (OWN_WINDOW, "1,2")]);
        assert_eq!((silly.volume(), silly.rate(), silly.subtitle_size()), (1., 1., 1.));
        assert_eq!(silly.own_window(), None);
        assert_eq!(device(&[(RATE, "1.5")]).rate(), 1.5);
        assert_eq!(device(&[(OWN_WINDOW, "-40,20,480")]).own_window(), Some([-40., 20., 480.]));
        assert_eq!(device(&[(OWN_WINDOW, "1,2,3,4")]).own_window(), None);
        let small = |wide| device(wide).small_wide();
        assert_eq!((small(&[]), small(&[(SMALL_WIDE, "inf")]), small(&[(SMALL_WIDE, "-5")])), (None, None, None));
        assert_eq!(small(&[(SMALL_WIDE, "512")]), Some(512.));
    }

    #[test]
    fn the_nearest_corner_is_taken() {
        assert_eq!(Corner::near(0.1, 0.2), Corner::TopLeft);
        assert_eq!(Corner::near(0.9, 0.2), Corner::TopRight);
        assert_eq!(Corner::near(0.1, 0.9), Corner::BottomLeft);
        assert_eq!(Corner::near(0.6, 0.6), Corner::BottomRight);
    }

    #[test]
    fn the_last_full_screen_counts_only_when_wanted() {
        assert!(device(&[(FULL, "true")]).opens_full());
        assert!(!device(&[(FULL, "true"), (own::PLAYER_LEFT, "false")]).opens_full());
    }
}
