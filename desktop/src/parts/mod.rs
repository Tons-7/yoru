#![allow(dead_code)]

pub mod button;
pub mod caption;
pub mod card;
pub mod controls;
pub mod empty;
pub mod flight;
pub mod glide;
pub mod grow;
pub mod layers;
pub mod menu;
pub mod motion;
pub mod moves;
pub mod rows;
pub mod settle;
pub mod shelf;
pub mod sight;
pub mod stage;
pub mod toast;
pub mod touch;

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui::prelude::*;
use gpui::{App, BoxShadow, Global, Hsla, Keystroke, SharedString, Svg, Window, point, px, svg};
use gpui_kit::component::tooltip::Tooltip;

use crate::look::{self, Class, Look};

pub const RAIL: f32 = 80.;
pub const BAR: f32 = 48.;
pub const TARGET: f32 = 44.;
pub const NARROW: f32 = 600.;
pub const EDGE: f32 = 24.;
pub const DOCK: f32 = 64.;
pub const DOCK_WIDE: f32 = 540.;
pub const DOCK_UNDER: f32 = 14.;
pub const DOCK_ROOM: f32 = DOCK + DOCK_UNDER + 10.;

static DOCKED: AtomicBool = AtomicBool::new(false);
static KEYBOARD: AtomicBool = AtomicBool::new(false);
static FLAT: AtomicBool = AtomicBool::new(false);

fn is_flat(height: f32) -> bool {
    if keyboard_open() { FLAT.load(Ordering::Relaxed) } else { height < LOW }
}

pub fn keyboard_open() -> bool {
    KEYBOARD.load(Ordering::Relaxed)
}

pub fn keyboard(open: bool) -> bool {
    KEYBOARD.swap(open, Ordering::Relaxed) != open
}

pub fn docked() -> bool {
    DOCKED.load(Ordering::Relaxed)
}

pub fn dock(at_the_bottom: bool) {
    DOCKED.store(at_the_bottom, Ordering::Relaxed);
}

pub fn rail() -> f32 {
    if docked() { 0. } else { RAIL }
}

pub fn turn_phone(window: &Window) {
    if on_phone() && !keyboard_open() {
        let size = window.viewport_size();
        let tall = f32::from(size.height) * 16. / f32::from(window.rem_size());
        FLAT.store(tall < LOW, Ordering::Relaxed);
        dock(tall >= LOW || size.width <= size.height);
    }
}

pub fn on_phone() -> bool {
    static PHONE: LazyLock<bool> = LazyLock::new(|| {
        cfg!(target_os = "android") || cfg!(feature = "driver") && std::env::var_os("YORU_PHONE").is_some()
    });
    *PHONE
}

pub fn typing(window: &Window) -> bool {
    window.context_stack().iter().any(|part| part.contains("Input"))
}

pub fn is_letter(press: &Keystroke) -> bool {
    let held = press.modifiers;
    !held.control && !held.alt && !held.platform && press.key.chars().count() == 1
}

pub fn walks_the_page(press: &Keystroke) -> bool {
    let keys = ["pagedown", "pageup", "home", "end", "down", "up"];
    !press.modifiers.modified() && keys.contains(&press.key.as_str())
}

pub fn icon(name: &'static str) -> Svg {
    debug_assert!(crate::assets::has_icon(name), "no icon called {name}");
    svg().path(SharedString::from(format!("icons/{name}.svg"))).flex_none()
}

pub fn ring(look: &Look) -> Vec<BoxShadow> {
    let line = |colour: Hsla, wide: f32| BoxShadow {
        color: colour,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(wide),
        inset: false,
    };
    vec![line(look.accent_text, look.ring + 2.), line(look.page, 2.)]
}

pub fn ring_inside(look: &Look) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: look.accent_text,
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(look.ring),
        inset: true,
    }]
}

pub fn tip(words: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let words = words.into();
    move |window, cx| Tooltip::new(words.clone()).build(window, cx)
}

struct Below(f32);

impl Global for Below {}

pub fn below(cx: &App) -> f32 {
    cx.try_global::<Below>().map_or(0., |below| below.0)
}

pub fn keep_below(room: f32, cx: &mut App) {
    if below(cx) != room {
        cx.set_global(Below(room));
    }
}

const LOW: f32 = 500.;
const FOLDS_UNDER: f32 = 800.;
const SMALLEST_COVER: f32 = 120.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    pub class: Class,
    pub page: f32,
    pub content: f32,
    pub height: f32,
}

impl Space {
    pub fn of(window: &Window) -> Self {
        let one = f32::from(window.rem_size()) / 16.;
        let size = window.viewport_size();
        Self::new(f32::from(size.width) / one, f32::from(size.height) / one)
    }

    pub fn new(width: f32, height: f32) -> Self {
        let page = (width - rail()).max(0.);
        let class = if on_phone() && is_flat(height) { Class::S } else { Class::of(page) };
        Self { class, page, content: (page - 2. * class.side()).max(0.), height }
    }

    pub fn narrow(self) -> bool {
        self.page < NARROW
    }

    pub fn flat(self) -> bool {
        on_phone() && is_flat(self.height)
    }

    pub fn low(self) -> bool {
        on_phone() || self.height < FOLDS_UNDER
    }

    pub fn left(self) -> f32 {
        rail() + self.class.side()
    }

    pub fn columns(self, least: f32, gap: f32) -> usize {
        (((self.content + gap) / (least + gap)).floor() as usize).max(1)
    }

    pub fn covers(self, size: &str, gap: f32) -> usize {
        let least = match size {
            "small" => 128.,
            "medium" => 152.,
            _ => 200.,
        };
        let least = if self.class == Class::XL { least + 24. } else { least };
        let fewest = if self.content >= 2. * SMALLEST_COVER + gap { 2 } else { 1 };
        self.columns(least, gap).max(fewest)
    }

    pub fn column(self, count: usize, gap: f32) -> f32 {
        (self.content - gap * (count.max(1) - 1) as f32) / count.max(1) as f32
    }
}

pub fn look(cx: &App) -> &Look {
    look::of(cx)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn free_scrolls(folder: &Path, found: &mut Vec<String>) {
        for item in std::fs::read_dir(folder).unwrap().flatten() {
            let path = item.path();
            if path.is_dir() {
                free_scrolls(&path, found);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let text: String = std::fs::read_to_string(&path).unwrap().split_whitespace().collect();
                let call = concat!(".overflow_y", "_scroll()");
                let free = text.split(call).skip(1).filter(|after| !after.starts_with(".restrict_scroll_to_axis()"));
                found.extend(free.map(|_| path.display().to_string()));
            }
        }
    }

    #[test]
    fn a_sideways_swipe_never_moves_a_page_up_or_down() {
        let mut found = Vec::new();
        free_scrolls(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut found);
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn covers_fill_the_width_as_designed() {
        for (width, columns, cover) in [(900., 4, 181.), (1360., 7, 157.7), (1707., 9, 157.7), (2560., 12, 181.3)] {
            let space = Space::new(width, 860.);
            let least = if space.class == Class::XL { 176. } else { 152. };
            assert_eq!(space.columns(least, 16.), columns, "{width}");
            assert!((space.column(columns, 16.) - cover).abs() < 1., "{width}: {}", space.column(columns, 16.));
        }
    }

    #[test]
    fn a_tiny_page_still_has_one_column() {
        let space = Space::new(100., 100.);
        assert_eq!((space.columns(152., 16.), space.content), (1, 0.));
    }
}
