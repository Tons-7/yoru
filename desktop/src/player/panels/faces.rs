use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Div, HitboxBehavior, Hsla, LongPressEvent, MouseButton, Role, SharedString, Stateful, Toggled, TouchPhase,
    Window, canvas, div, px,
};
use gpui_kit::TestSupportExt as _;

use super::room::{initial, reaction_name};
use crate::images::picture;
use crate::look::{Look, u};
use crate::parts::{TARGET, ring_inside};
use crate::rules::room::{EMOJI, REACTIONS};

pub type Took = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;

pub const TRAY: f32 = TARGET * REACTIONS.len() as f32;
const FEWEST: usize = 4;

pub fn avatar(name: &str, url: Option<SharedString>, size: f32, look: &Look) -> Div {
    let letter = initial(name);
    let plain = |look: &Look| {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(look.control_hover)
            .text_color(look.text)
            .text_size(u(size * 0.42))
            .font_weight(gpui::FontWeight::SEMIBOLD)
    };
    let face = match url {
        None => plain(look).child(letter).into_any_element(),
        Some(url) => {
            let missing = plain(look).child(letter);
            picture(url).size_full().rounded_full().missing(move |_, _| missing).into_any_element()
        }
    };
    div().flex_none().size(u(size)).rounded_full().overflow_hidden().child(face)
}

pub fn dot(colour: Hsla, edge: Hsla) -> Div {
    div().absolute().right(px(-1.)).bottom(px(-1.)).size(u(12.)).rounded_full().bg(colour).border_2().border_color(edge)
}

pub fn emoji_button(id: &str, emoji: &'static str, on: bool, look: &Look, took: &Took) -> Stateful<Div> {
    let (over, took) = (look.control_hover, took.clone());
    let name = match reaction_name(emoji) {
        "Emoji" => format!("Emoji {emoji}"),
        name => name.to_string(),
    };
    div()
        .id(SharedString::from(format!("{id}-{emoji}")))
        .role(Role::Button)
        .aria_label(name)
        .when(on, |one| one.aria_toggled(Toggled::True).bg(look.tint_strong).border_1().border_color(look.accent_text))
        .flex()
        .items_center()
        .justify_center()
        .min_w_0()
        .h(u(TARGET))
        .rounded(u(10.))
        .text_size(u(22.))
        .cursor_pointer()
        .hover(move |one| one.bg(over))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            took(emoji, event.modifiers().shift, window, cx);
        })
        .child(emoji)
}

pub fn other_emoji() -> Vec<&'static str> {
    EMOJI.into_iter().filter(|emoji| !REACTIONS.contains(emoji)).collect()
}

pub fn tray_across(wide: f32) -> usize {
    if wide >= TRAY { REACTIONS.len() } else { FEWEST }
}

pub fn across(wide: f32, most: usize) -> usize {
    ((wide / TARGET).floor() as usize).clamp(FEWEST, most)
}

pub fn cells(
    id: &str,
    all: &[&'static str],
    across: usize,
    at: Option<usize>,
    on: impl Fn(&str) -> bool,
    look: &Look,
    took: &Took,
) -> Div {
    let cells = all.iter().enumerate().map(|(place, emoji)| {
        emoji_button(id, emoji, on(emoji), look, took)
            .when(at == Some(place), |one| one.aria_active_descendant().shadow(ring_inside(look)))
            .test_support()
    });
    div().grid().grid_cols(across as u16).children(cells.collect::<Vec<_>>())
}

pub fn tray(id: &str, wide: f32, at: Option<usize>, on: impl Fn(&str) -> bool, look: &Look, took: &Took) -> Div {
    cells(id, &REACTIONS, tray_across(wide), at, on, look, took)
        .rounded(u(10.))
        .bg(look.control)
        .when(look.outline > 0., |tray| tray.border_1().border_color(look.line))
}

pub fn walked(at: usize, key: &str, count: usize, across: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match key {
        "left" => at.saturating_sub(1),
        "right" => (at + 1).min(last),
        "up" => at.checked_sub(across).unwrap_or(at),
        "down" if at / across == last / across => at,
        "down" => (at + across).min(last),
        "home" => 0,
        "end" => last,
        _ => return None,
    })
}

pub fn held(run: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &LongPressEvent, phase, window, cx| {
                let starts = phase.bubble() && event.phase == TouchPhase::Started;
                if starts && !window.default_prevented() && hitbox.is_hovered(window) {
                    window.prevent_default();
                    cx.stop_propagation();
                    run(window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reactions_stand_in_even_rows() {
        assert_eq!([320., 352., 383., 463.].map(tray_across), [4, 8, 8, 8]);
        assert_eq!([100., 320., 383., 463.].map(|wide| across(wide, 8)), [4, 7, 8, 8]);
        assert_eq!((across(748., 12), EMOJI.len() % 12), (12, 0));
        assert_eq!(other_emoji().len(), EMOJI.len() - REACTIONS.len());
    }

    #[test]
    fn arrows_walk_the_emoji_and_stop_at_the_edges() {
        let go = |at, key| walked(at, key, 36, 8);
        assert_eq!((go(0, "left"), go(0, "right"), go(35, "right")), (Some(0), Some(1), Some(35)));
        assert_eq!((go(3, "up"), go(11, "up")), (Some(3), Some(3)));
        assert_eq!((go(3, "down"), go(30, "down"), go(33, "down")), (Some(11), Some(35), Some(33)));
        assert_eq!((go(9, "home"), go(9, "end"), go(9, "a")), (Some(0), Some(35), None));
        assert_eq!(walked(0, "right", 0, 8), None);
    }
}
