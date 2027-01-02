use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, BoxShadow, Div, ElementId, FocusHandle, Hsla, KeyDownEvent, Role, SharedString, Stateful, Window,
    div, point, px,
};
use gpui_kit::TestSupportExt as _;

use super::strip::Ghost;
use crate::frame::CloseTop;
use crate::look::{self, u};
use crate::parts::menu::Item;
use crate::parts::{TARGET, icon, ring, tip};

pub type MoveTo = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

#[derive(Clone)]
pub struct Held {
    list: &'static str,
    at: usize,
    move_to: MoveTo,
}

#[derive(Clone)]
pub struct Rung {
    pub list: &'static str,
    pub title: SharedString,
    pub at: usize,
    pub count: usize,
    pub move_to: MoveTo,
}

pub fn key_to(key: &str, at: usize, count: usize) -> Option<usize> {
    let to = match key {
        "up" => at.checked_sub(1)?,
        "down" => at + 1,
        "home" => 0,
        "end" => count.checked_sub(1)?,
        _ => return None,
    };
    (to < count && to != at).then_some(to)
}

impl Rung {
    pub fn grip(&self, focus: &FocusHandle, cx: &App) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let (at, count) = (self.at, self.count);
        let move_to = self.move_to.clone();
        let held = Held { list: self.list, at, move_to: move_to.clone() };
        let ghost = self.title.clone();
        let ring = ring(look);
        let over = look.control;
        let name = format!("Reorder {}, {} of {count}; arrow keys move it", self.title, at + 1);
        div()
            .id("grip")
            .role(Role::Button)
            .aria_label(SharedString::from(name))
            .track_focus(&focus.clone().tab_stop(true))
            .size(u(TARGET))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(u(10.))
            .cursor_grab()
            .hover(move |it| it.bg(over))
            .focus_visible(move |it| it.shadow(ring))
            .tooltip(tip("Drag to reorder"))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                if matches!(event.keystroke.key.as_str(), "up" | "down" | "home" | "end") {
                    cx.stop_propagation();
                }
                if let Some(to) = key_to(&event.keystroke.key, at, count) {
                    move_to(at, to, window, cx);
                }
            })
            .on_drag(held, move |_, _, _, cx| cx.new(|_| Ghost(ghost.clone())))
            .child(icon("grip-vertical").size(u(18.)).text_color(look.muted))
            .test_support()
    }

    pub fn row(&self, id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
        let look = look::of(cx);
        let (list, at, accent) = (self.list, self.at, look.accent);
        div()
            .id(id)
            .w_full()
            .flex()
            .items_center()
            .gap(u(8.))
            .p(u(6.))
            .rounded(u(12.))
            .bg(look.card)
            .when(look.plain, |it| it.border_1().border_color(look.line))
            .drag_over::<Held>(move |style, held, _, _| {
                if held.list == list && held.at != at { style.shadow(edge(held.at > at, accent)) } else { style }
            })
            .on_drop(move |held: &Held, window, cx| {
                if held.list == list && held.at != at {
                    (held.move_to)(held.at, at, window, cx);
                }
            })
    }

    pub fn moves(&self) -> Vec<Item> {
        let (at, last) = (self.at, self.count.saturating_sub(1));
        let item = |words: &'static str, sign: &'static str, to: usize| {
            let move_to = self.move_to.clone();
            let off = (to == at).then(|| SharedString::from(if at == 0 { "Already first" } else { "Already last" }));
            Item::run(words, move |window, cx| move_to(at, to, window, cx)).icon(sign).off(off)
        };
        vec![
            item("Move to top", "arrow-up-to-line", 0),
            item("Move up", "arrow-up", at.saturating_sub(1)),
            item("Move down", "arrow-down", (at + 1).min(last)),
            item("Move to bottom", "arrow-down-to-line", last),
        ]
    }
}

fn edge(above: bool, colour: Hsla) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: colour,
        offset: point(px(0.), px(if above { -4. } else { 4. })),
        blur_radius: px(0.),
        spread_radius: px(0.),
        inset: false,
    }]
}

pub fn stay(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    let focus = focus.clone();
    window.defer(cx, move |window, cx| focus.focus(window, cx));
}

pub fn lets_go(it: Stateful<Div>) -> Stateful<Div> {
    it.on_action(|_: &CloseTop, window, cx| {
        if !cx.has_active_drag() || !cx.stop_active_drag(window) {
            cx.propagate();
        }
    })
}

pub fn told(words: impl Into<SharedString>, button: Option<AnyElement>, cx: &App) -> Div {
    let look = look::of(cx);
    div()
        .p(u(16.))
        .flex()
        .items_center()
        .justify_between()
        .gap(u(12.))
        .rounded(u(12.))
        .bg(look.card)
        .text_color(look.body)
        .child(div().min_w_0().child(words.into()))
        .children(button)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_only_where_there_is_room() {
        assert_eq!(key_to("up", 0, 3), None);
        assert_eq!(key_to("up", 2, 3), Some(1));
        assert_eq!(key_to("down", 2, 3), None);
        assert_eq!(key_to("down", 0, 3), Some(1));
        assert_eq!(key_to("home", 0, 3), None);
        assert_eq!(key_to("end", 0, 3), Some(2));
        assert_eq!(key_to("end", 0, 0), None);
        assert_eq!(key_to("x", 0, 3), None);
    }
}
