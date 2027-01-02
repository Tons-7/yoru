use gpui::prelude::*;
use gpui::{App, FocusHandle, Global, Role, SharedString, Window, div};

use crate::here::alone;
use crate::look::{self, Words, u};
use crate::nav;
use crate::pages::settings::own;
use crate::parts::Space;
use crate::parts::controls::segments;
use crate::rules::schedule::Clock;
use crate::state::places::{Library, Place};

pub const HEAD: f32 = 56.;
const KEPT: &str = "yoru.library.view";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Mine,
    History,
    Local,
}

#[derive(Default)]
struct Left {
    list: Option<Library>,
    on_tabs: bool,
}

impl Global for Left {}

impl View {
    fn word(self) -> &'static str {
        match self {
            Self::Mine => "",
            Self::History => "history",
            Self::Local => "local",
        }
    }

    fn read(word: &str) -> Self {
        [Self::History, Self::Local].into_iter().find(|view| view.word() == word).unwrap_or(Self::Mine)
    }

    fn place(self) -> Place {
        match self {
            Self::Mine => Place::Library(Library::default()),
            Self::History => Place::History(Default::default()),
            Self::Local => Place::Local(Default::default()),
        }
    }
}

pub fn last_used(cx: &mut App) -> Place {
    own::install(cx);
    match View::read(&own::get(KEPT, cx)) {
        View::Local if alone() => Place::Library(Library::default()),
        view => view.place(),
    }
}

pub fn used(view: View, cx: &mut App) {
    if own::get(KEPT, cx) != view.word() {
        let _ = own::set(KEPT, view.word(), cx);
    }
}

pub fn left_list(place: &Library, cx: &mut App) {
    cx.default_global::<Left>().list = Some(place.clone());
}

fn go(view: View, window: &mut Window, cx: &mut App) {
    let by_key = window.last_input_was_keyboard();
    let left = cx.default_global::<Left>();
    left.on_tabs = by_key;
    let place = match (view, left.list.clone()) {
        (View::Mine, Some(list)) => Place::Library(list),
        _ => view.place(),
    };
    used(view, cx);
    nav::change(place, window, cx);
}

pub fn land(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    if focus.is_focused(window) && std::mem::take(&mut cx.default_global::<Left>().on_tabs) {
        window.defer(cx, |window, cx| window.focus_next(cx));
    }
}

pub fn switcher(now: View) -> impl IntoElement {
    let views = segments("library-view", "Library", now).part(View::Mine, "My list").part(View::History, "History");
    let views = if alone() && now != View::Local { views } else { views.part(View::Local, "Local files") };
    div().flex_1().min_w_0().flex().child(views.on_change(|view, window, cx| go(view, window, cx)))
}

pub fn title(spoken: &'static str, window: &Window, cx: &App) -> impl IntoElement + use<> {
    let narrow = Space::of(window).narrow();
    div()
        .id("page-title")
        .role(Role::Heading)
        .aria_level(1)
        .aria_label(spoken)
        .flex_none()
        .title_words()
        .text_color(look::of(cx).text)
        .when(!narrow, |title| title.mr(u(20.)).child("Library"))
}

pub fn note(words: impl Into<SharedString>, cx: &App) -> gpui::Div {
    div().small_words().text_color(look::of(cx).muted).child(words.into())
}

pub fn clock() -> Clock {
    crate::actions::clock()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_view_is_read_again() {
        for view in [View::Mine, View::History, View::Local] {
            assert_eq!(View::read(view.word()), view);
        }
        assert_eq!(View::read("nonsense"), View::Mine);
    }
}
