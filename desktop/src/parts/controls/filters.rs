use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, ElementId, Entity, FocusHandle, Focusable, KeyDownEvent, Pixels, Role, SharedString,
    WeakEntity, Window, canvas, div,
};
use gpui_kit::TestSupportExt as _;

use super::super::button::{button, icon_button};
use super::super::layers::{self, At};
use super::super::{Space, ring_inside};
use super::choices::{Choices, Told};
use super::kept;
use super::pill::Pill;
use crate::look::{self, Words, u};

const WIDE: f32 = 600.;
const RAIL: f32 = 172.;
const RAIL_SMALL: f32 = 124.;
const ROW: f32 = 48.;
const TALLEST: f32 = 392.;
const LEAST: f32 = 180.;
const FOOT: f32 = 60.;
const AROUND: f32 = 32.;
const MOST_OF_WINDOW: f32 = 0.8;

type Run = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Filters {
    id: ElementId,
    parts: Vec<Told>,
    small: bool,
    given: bool,
    clear: Option<Run>,
}

pub fn filters(id: impl Into<ElementId>) -> Filters {
    Filters { id: id.into(), parts: Vec::new(), small: false, given: false, clear: None }
}

impl Filters {
    pub fn part(mut self, pill: Pill) -> Self {
        self.parts.push(pill.told);
        self
    }

    pub fn small(self, small: bool) -> Self {
        Self { small, ..self }
    }

    pub fn given(self, given: bool) -> Self {
        Self { given, ..self }
    }

    pub fn on_clear(self, clear: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { clear: Some(Rc::new(clear)), ..self }
    }
}

fn set_in(parts: &[Told]) -> usize {
    parts.iter().map(|part| part.picked.len()).sum()
}

fn words_for(set: usize) -> String {
    if set > 0 { format!("Filters · {set}") } else { "Filters".into() }
}

fn picked_words(part: &Told) -> SharedString {
    part.picked.iter().map(|value| part.label_of(value).to_string()).collect::<Vec<_>>().join(", ").into()
}

fn stepped(at: usize, count: usize, key: &str) -> Option<usize> {
    match key {
        "down" => Some((at + 1) % count.max(1)),
        "up" => Some((at + count.max(1) - 1) % count.max(1)),
        "home" => Some(0),
        "end" => count.checked_sub(1),
        _ => None,
    }
}

fn body_height(window: f32) -> f32 {
    (window * MOST_OF_WINDOW - FOOT - AROUND).clamp(LEAST, TALLEST)
}

struct Panel {
    parts: Vec<Told>,
    at: usize,
    list: Entity<Choices>,
    rail: FocusHandle,
    small: bool,
    clear: Option<Run>,
}

impl Focusable for Panel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.rail.clone()
    }
}

impl Panel {
    fn new(parts: Vec<Told>, small: bool, clear: Option<Run>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let list = Self::list_of(&parts[0], small, window, cx);
        Self { parts, at: 0, list, rail: cx.focus_handle().tab_stop(true), small, clear }
    }

    fn list_of(part: &Told, small: bool, window: &mut Window, cx: &mut Context<Self>) -> Entity<Choices> {
        let part = part.clone();
        cx.new(|cx| Choices::inside(part, !small, window, cx))
    }

    fn turn(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if at == self.at {
            return;
        }
        self.at = at;
        self.list = Self::list_of(&self.parts[at], self.small, window, cx);
        if let Some(typed) = self.parts[at].typed.clone() {
            window.defer(cx, move |window, cx| typed(SharedString::default(), window, cx));
        }
        cx.notify();
    }

    fn tell(&mut self, parts: Vec<Told>, window: &mut Window, cx: &mut Context<Self>) {
        let moved = parts.iter().zip(&self.parts).any(|(new, old)| new.picked != old.picked);
        let came = self.parts[self.at].items.is_empty() && self.parts[self.at].typed.is_none();
        let came = came && !parts[self.at].items.is_empty();
        self.parts = parts;
        let part = self.parts[self.at].clone();
        if came {
            let held = self.list.focus_handle(cx).contains_focused(window, cx);
            self.list = Self::list_of(&part, self.small, window, cx);
            if held {
                self.list.focus_handle(cx).focus(window, cx);
            }
        } else {
            self.list.update(cx, |list, cx| list.tell(part, cx));
        }
        if moved || came {
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.rail.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if matches!(key, "enter" | "space" | "right") {
            self.list.focus_handle(cx).focus(window, cx);
        } else if let Some(to) = stepped(self.at, self.parts.len(), key) {
            self.turn(to, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }

    fn rail(&self, by_key: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let rows = self.parts.iter().enumerate().map(|(at, part)| {
            let here = at == self.at;
            let picked = picked_words(part);
            let spoken =
                if picked.is_empty() { part.title.clone() } else { format!("{}: {picked}", part.title).into() };
            let ink = if here { look.text } else { look.body };
            let over = look.hover_row;
            let ring = ring_inside(&look);
            div()
                .id(("part", at))
                .role(Role::Tab)
                .aria_label(spoken)
                .aria_selected(here)
                .h(u(ROW))
                .px(u(12.))
                .flex()
                .flex_col()
                .justify_center()
                .rounded(u(8.))
                .cursor_pointer()
                .when(here, |row| row.bg(look.control))
                .when(!here, |row| row.hover(move |row| row.bg(over)))
                .when(here && by_key, |row| row.shadow(ring))
                .on_click(cx.listener(move |panel, _, window, cx| {
                    panel.rail.clone().focus(window, cx);
                    panel.turn(at, window, cx);
                }))
                .child(div().label_words().truncate().text_color(ink).child(part.title.clone()))
                .when(!picked.is_empty(), |row| {
                    row.child(div().tiny_words().truncate().text_color(look.accent_text).child(picked))
                })
                .test_support()
        });
        div()
            .id("parts")
            .role(Role::TabList)
            .aria_label("Filter by")
            .track_focus(&self.rail)
            .on_key_down(cx.listener(Self::key))
            .flex_none()
            .w(u(if self.small { RAIL_SMALL } else { RAIL }))
            .h_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .p(u(6.))
            .flex()
            .flex_col()
            .gap(u(2.))
            .border_r_1()
            .border_color(look.line)
            .children(rows)
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let line = look::of(cx).line;
        let height = body_height(Space::of(window).height);
        self.list.update(cx, |list, _| list.fit(height));
        let by_key = self.rail.is_focused(window) && window.last_input_was_keyboard();
        let clear = self.clear.clone().filter(|_| set_in(&self.parts) > 0);
        let clear = clear
            .map(|clear| button("clear-all", "Clear filters").plain().on_click(move |_, window, cx| clear(window, cx)));
        div()
            .id("filter-panel")
            .flex()
            .flex_col()
            .child(
                div()
                    .h(u(height))
                    .flex()
                    .child(self.rail(by_key, cx))
                    .child(div().flex_1().min_w_0().h_full().overflow_hidden().child(self.list.clone())),
            )
            .child(
                div()
                    .h(u(FOOT))
                    .px(u(12.))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(line)
                    .children(clear)
                    .child(div().flex_1())
                    .child(button("filters-done", "Done").main().on_click(|_, window, cx| {
                        layers::close(window, cx);
                    })),
            )
    }
}

#[derive(Default)]
struct Seat {
    place: Rc<Cell<Bounds<Pixels>>>,
    open: Option<WeakEntity<Panel>>,
}

fn open(seat: &Entity<Seat>, parts: Vec<Told>, clear: Option<Run>, window: &mut Window, cx: &mut App) {
    if parts.is_empty() {
        return;
    }
    let small = Space::of(window).narrow();
    let place = seat.read(cx).place.get();
    let panel = cx.new(|cx| Panel::new(parts, small, clear, window, cx));
    let weak = panel.downgrade();
    let id = layers::panel("Filters", panel, At::UnderRight(place), WIDE, window, cx);
    seat.update(cx, |seat, cx| {
        seat.open = Some(weak);
        cx.notify();
    });
    let (seat, view) = (seat.clone(), seat.entity_id());
    let closed = move |_: &mut Window, cx: &mut App| {
        seat.update(cx, |seat, _| seat.open = None);
        cx.notify(view);
    };
    layers::when_closed(id, closed, window, cx);
}

impl RenderOnce for Filters {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, parts, small, given, clear } = self;
        let seat = kept(id.clone(), window, cx, |_, _| Seat::default());
        let shown = seat.read(cx).open.as_ref().and_then(WeakEntity::upgrade);
        let is_open = shown.is_some();
        if let Some(panel) = shown {
            let parts = parts.clone();
            window.defer(cx, move |window, cx| panel.update(cx, |panel, cx| panel.tell(parts, window, cx)));
        }
        let set = if given { 0 } else { set_in(&parts) };
        let place = seat.read(cx).place.clone();
        let face = if small {
            icon_button(id, "funnel", words_for(set)).usual()
        } else {
            button(id, words_for(set)).icon("funnel")
        };
        let face = face.on(set > 0).opens(is_open).on_click(move |_, window, cx| {
            open(&seat, parts.clone(), clear.clone(), window, cx);
        });
        let measure = canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().inset_0();
        div().relative().flex_none().child(measure).child(face)
    }
}

#[cfg(test)]
mod tests {
    use super::super::pill;
    use super::*;
    use crate::parts::controls::Choice;

    #[test]
    fn the_button_counts_every_choice() {
        let genres = pill("genre", "Genre").many().picked(["Action", "Drama"]).told;
        let year = pill("year", "Year").picked(["2024"]).told;
        assert_eq!(words_for(set_in(&[])), "Filters");
        assert_eq!(words_for(set_in(&[genres, year])), "Filters · 3");
    }

    #[test]
    fn a_kind_says_what_is_picked_in_it() {
        let choices = vec![Choice::new("MOVIE", "Films"), Choice::new("OVA", "OVA")];
        let part = pill("format", "Format").many().choices(choices).picked(["OVA", "MOVIE"]).told;
        assert_eq!(picked_words(&part), "OVA, Films");
    }

    #[test]
    fn arrows_go_round_the_kinds() {
        assert_eq!((stepped(6, 7, "down"), stepped(0, 7, "up")), (Some(0), Some(6)));
        assert_eq!((stepped(3, 7, "home"), stepped(3, 7, "end"), stepped(3, 7, "x")), (Some(0), Some(6), None));
    }

    #[test]
    fn the_panel_fits_a_low_window() {
        assert_eq!(body_height(1067.), TALLEST);
        assert_eq!(body_height(393.), 393. * MOST_OF_WINDOW - FOOT - AROUND);
        assert_eq!(body_height(200.), LEAST);
    }
}
