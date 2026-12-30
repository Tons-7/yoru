use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, Div, Hsla, Role, SharedString, Stateful, Toggled, Window, div, px};
use gpui_kit::TestSupportExt as _;

use super::room::{initial, reaction_name};
use crate::images::picture;
use crate::look::{Look, Words as _, u};
use crate::parts::{TARGET, ring_inside};
use crate::rules::room::{EMOJI, REACTIONS};

pub type Took = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;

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
    let (over, ring, took) = (look.control_hover, ring_inside(look), took.clone());
    let name = match reaction_name(emoji) {
        "Emoji" => format!("Emoji {emoji}"),
        name => name.to_string(),
    };
    div()
        .id(SharedString::from(format!("{id}-{emoji}")))
        .role(Role::Button)
        .aria_label(name)
        .when(on, |one| one.aria_toggled(Toggled::True).bg(look.tint_strong).border_1().border_color(look.accent_text))
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(u(TARGET))
        .rounded(u(8.))
        .text_size(u(22.))
        .cursor_pointer()
        .hover(move |one| one.bg(over))
        .focus_visible(move |one| one.shadow(ring))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            took(emoji, event.modifiers().shift, window, cx);
        })
        .child(emoji)
}

pub fn quick(id: &str, on: impl Fn(&str) -> bool, look: &Look, took: &Took) -> Div {
    let all = REACTIONS.map(|emoji| emoji_button(id, emoji, on(emoji), look, took).test_support());
    div().flex().flex_wrap().gap(u(2.)).children(all)
}

pub fn grid(id: &str, all: bool, on: impl Fn(&str) -> bool, look: &Look, took: &Took) -> Div {
    let shown = EMOJI.into_iter().filter(|emoji| all || !REACTIONS.contains(emoji));
    let shown = shown.map(|emoji| emoji_button(id, emoji, on(emoji), look, took).test_support());
    div().flex().flex_wrap().gap(u(2.)).children(shown.collect::<Vec<_>>())
}

pub fn words_line(words: impl Into<SharedString>, look: &Look) -> Div {
    div().small_words().text_color(look.body).child(words.into())
}
