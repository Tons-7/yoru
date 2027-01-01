use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Entity, Global, SharedString, Subscription, Window, px};
use gpui_kit::base::{ReduceMotionPreference, set_reduce_motion_preference};
use gpui_kit::component::Theme;

use super::own::{self, Own};
use super::table::own_row;
use crate::alerts;
use crate::parts::button::{Button, button};
use crate::parts::{dock, docked, on_phone};

const SIZES: std::ops::RangeInclusive<f32> = 0.5..=2.;
const ALERTS: &str = "alerts-here";

type Test = Rc<dyn Fn(&mut App) -> Result<(), SharedString>>;

struct Testing(Test);

impl Global for Testing {}

pub fn test_alert_with(run: impl Fn(&mut App) -> Result<(), SharedString> + 'static, cx: &mut App) {
    cx.set_global(Testing(Rc::new(run)));
}

pub fn test_button(cx: &App) -> Button {
    if let Some(settings) = alerts::settings_button().filter(|_| alerts::blocked(cx)) {
        return settings;
    }
    let test = cx.try_global::<Testing>().map(|testing| testing.0.clone());
    let off = test.is_none().then(|| SharedString::from("Alerts can't show from this app yet"));
    button("send-a-test", "Send a test").off(off).on_click(move |_, _, cx| {
        let Some(test) = &test else { return };
        match test(cx) {
            Ok(()) => own::tell(ALERTS, "Sent", cx),
            Err(why) => own::blame(ALERTS, why, cx),
        }
    })
}

fn next_size(now: &str, step: i32) -> Option<&'static str> {
    let sizes = own_row("own.size")?.choices;
    let at = sizes.iter().position(|(size, _)| *size == now)?;
    let next = at.saturating_add_signed(step as isize).min(sizes.len() - 1);
    Some(sizes[next].0)
}

pub fn grow(step: i32, cx: &mut App) {
    let now = here("own.size", cx);
    let next = if step == 0 { Some("1") } else { next_size(&now, step) };
    if let Some(next) = next {
        let _ = own::set(own::SIZE, if next == "1" { "" } else { next }, cx);
    }
}

struct Live {
    size: f32,
    motion: String,
    _ear: Subscription,
}

struct Following(#[allow(dead_code)] Entity<Live>);

impl Global for Following {}

pub fn here(id: &str, cx: &App) -> String {
    let Some(row) = own_row(id) else { return String::new() };
    let kept = own::get(row.key, cx);
    if row.takes(&kept) { kept } else { row.default.into() }
}

fn tried_size() -> Option<f32> {
    if !cfg!(feature = "driver") {
        return None;
    }
    std::env::var("YORU_SIZE").ok()?.parse().ok()
}

pub fn size(cx: &App) -> f32 {
    if let Some(size) = tried_size() {
        return size;
    }
    here("own.size", cx).parse().ok().filter(|size| SIZES.contains(size)).unwrap_or(1.)
}

fn at_the_bottom(cx: &App) -> bool {
    on_phone() || here("own.menu", cx) == "bottom"
}

pub fn fit(window: &mut Window, cx: &App) {
    window.set_rem_size(px(16. * size(cx)));
}

fn fit_all(cx: &mut App) {
    Theme::global_mut(cx).font_size = px(16. * size(cx));
    cx.defer(|cx| {
        for window in cx.windows() {
            let _ = window.update(cx, |_, window, cx| {
                fit(window, cx);
                window.refresh();
            });
        }
    });
}

fn wish(motion: &str) -> ReduceMotionPreference {
    match motion {
        "on" => ReduceMotionPreference::Reduce,
        "off" => ReduceMotionPreference::Allow,
        _ => ReduceMotionPreference::System,
    }
}

impl Live {
    fn settle(&mut self, _: Entity<Own>, cx: &mut Context<Self>) {
        let (motion, size) = (here("own.motion", cx), size(cx));
        if self.motion != motion {
            set_reduce_motion_preference(wish(&motion), cx);
            self.motion = motion;
        }
        let moved = !on_phone() && docked() != at_the_bottom(cx);
        if moved {
            dock(at_the_bottom(cx));
        }
        if self.size != size || moved {
            self.size = size;
            fit_all(cx);
        }
    }
}

pub fn follow(cx: &mut App) {
    if cx.has_global::<Following>() {
        return;
    }
    let kept = own::install(cx);
    let (motion, size) = (here("own.motion", cx), size(cx));
    dock(at_the_bottom(cx));
    set_reduce_motion_preference(wish(&motion), cx);
    if size != 1. {
        fit_all(cx);
    }
    let live = cx.new(|cx| Live { size, motion, _ear: cx.observe(&kept, Live::settle) });
    cx.set_global(Following(live));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_in_size_stays_inside_the_choices() {
        assert_eq!(next_size("1", 1), Some("1.1"));
        assert_eq!(next_size("1", -1), Some("0.9"));
        assert_eq!(next_size("1.5", 1), Some("1.5"));
        assert_eq!(next_size("0.8", -1), Some("0.8"));
        assert_eq!(next_size("7", 1), None);
    }
}
