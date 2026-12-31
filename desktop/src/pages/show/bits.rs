use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, ElementId, FontWeight, Pixels, Role, SharedString, TextRun, Window,
    canvas, div, font, px,
};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Class, Words, u};
use crate::nav;
use crate::parts::button::button;
use crate::parts::shelf::heading;
use crate::parts::{Space, TARGET, ring};
use crate::state::places::Place;

pub const NOT_LOADED: &str = "Couldn't load this.";

pub type Where = Rc<Cell<Bounds<Pixels>>>;

pub fn held(at: &Where, child: impl IntoElement) -> Div {
    let at = at.clone();
    div()
        .relative()
        .flex_none()
        .child(canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {}).absolute().inset_0())
        .child(child)
}

pub fn go(place: Place) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        cx.stop_propagation();
        nav::open_as(place.clone(), nav::how(event, cx), window, cx);
    }
}

pub fn aside(place: Place) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        if event.is_middle_click() {
            nav::open_as(place.clone(), nav::how(event, cx), window, cx);
        }
    }
}

pub fn link(id: impl Into<ElementId>, words: impl Into<SharedString>, place: Place, cx: &App) -> AnyElement {
    let look = look::of(cx);
    let words = words.into();
    let (ring, over, line) = (ring(look), look.text, look.quiet);
    div()
        .id(id)
        .role(Role::Link)
        .aria_label(words.clone())
        .flex()
        .flex_none()
        .items_center()
        .min_h(u(TARGET))
        .min_w(u(TARGET))
        .my(u(-12.))
        .px(u(4.))
        .mx(u(-4.))
        .rounded(u(6.))
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(move |it| it.shadow(ring))
        .hover(move |it| it.text_color(over))
        .on_click(go(place.clone()))
        .on_aux_click(aside(place))
        .child(div().border_b_1().border_color(line).child(words))
        .test_support()
        .into_any_element()
}

pub fn padded(space: Space) -> Div {
    div().pl(u(space.left())).pr(u(space.class.side()))
}

pub const BETWEEN: f32 = 48.;

pub fn third(space: Space) -> Option<f32> {
    (space.class == Class::XL).then(|| (space.content - 2. * BETWEEN) / 3.)
}

pub fn head(
    name: impl Into<SharedString>,
    note: impl Into<SharedString>,
    tools: impl IntoElement,
    space: Space,
    cx: &App,
) -> Div {
    padded(space)
        .flex()
        .items_center()
        .justify_between()
        .gap(u(16.))
        .child(heading(name, note, cx).flex_1().min_w_0())
        .child(tools)
}

pub fn failed(
    id: &'static str,
    words: impl Into<SharedString>,
    again: impl Fn(&mut App) + 'static,
    space: Space,
    cx: &App,
) -> Div {
    let look = look::of(cx);
    padded(space)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(u(12.))
        .child(div().body_words().text_color(look.body).child(words.into()))
        .child(button((id, 0usize), "Try again").on_click(move |_, _, cx| again(cx)))
}

pub fn bone(width: f32, height: f32, cx: &App) -> Div {
    div().w(u(width)).h(u(height)).flex_none().rounded(u(8.)).bg(look::of(cx).card)
}

pub struct Letters {
    pub family: &'static str,
    pub size: f32,
    pub weight: FontWeight,
}

impl Letters {
    pub const BODY: Self = Self { family: look::TEXT, size: 14., weight: FontWeight::NORMAL };

    pub fn title(size: f32) -> Self {
        Self { family: look::TITLE, size, weight: FontWeight::SEMIBOLD }
    }

    pub fn lines(&self, text: &str, width: f32, window: &Window) -> usize {
        let one = f32::from(window.rem_size()) / 16.;
        let mut font = font(self.family);
        font.weight = self.weight;
        let run = TextRun {
            len: text.len(),
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_text(
            text.to_string().into(),
            px(self.size * one),
            &[run],
            Some(px(width * one)),
            None,
        );
        shaped.map_or(1, |lines| lines.iter().map(|line| line.wrap_boundaries.len() + 1).sum())
    }

    pub fn balanced(&self, text: &str, width: f32, window: &Window) -> f32 {
        let longest = text.split_whitespace().max_by_key(|word| word.chars().count()).unwrap_or_default();
        let split = |width| self.lines(longest, width, window).saturating_sub(1);
        let evened = even(width, |width| self.lines(text, width, window) + SPLIT * split(width));
        (evened + self.size * SPACE).min(width)
    }
}

const SPLIT: usize = 8;
const SPACE: f32 = 0.3;

fn even(width: f32, lines: impl Fn(f32) -> usize) -> f32 {
    let most = lines(width);
    if most < 2 {
        return width;
    }
    let (mut small, mut large) = (width / most as f32 * 0.8, width);
    while large - small > 4. {
        let middle = (small + large) / 2.;
        if lines(middle) > most { small = middle } else { large = middle }
    }
    (large + 1.).min(width)
}

#[cfg(test)]
mod even_tests {
    use super::even;

    fn wrapped(words: &[f32]) -> impl Fn(f32) -> usize + '_ {
        move |width| {
            let (mut lines, mut used) = (1, 0.);
            for word in words {
                if used > 0. && used + 10. + word > width {
                    (lines, used) = (lines + 1, 0.);
                }
                used += if used > 0. { 10. + word } else { *word };
            }
            lines
        }
    }

    #[test]
    fn no_word_is_left_alone_on_the_last_line() {
        let words = [70., 180., 30., 150., 100., 130., 20.];
        let lines = wrapped(&words);
        assert_eq!((lines(730.), lines(720.)), (2, 2));
        let width = even(730., &lines);
        assert_eq!(lines(width), 2);
        assert!(width < 480., "{width}");
        assert_eq!(even(900., &lines), 900.);
    }
}
