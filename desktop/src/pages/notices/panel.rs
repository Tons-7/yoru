use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, AnyView, App, Context, Entity, FocusHandle, Focusable, Global, KeyDownEvent, Role, ScrollHandle,
    SharedString, Window, div,
};
use gpui_kit::TestSupportExt as _;

use super::devices::DeviceCards;
use super::row::{self, Shown};
use super::{send, strip};
use crate::actions::clock;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::BAR;
use crate::parts::button::button;
use crate::parts::controls::skeleton;
use crate::parts::layers::{self, At};
use crate::rules::alerts::{self, PANEL_EMPTY};
use crate::server::schedule::Which;
use crate::state::fetching::{AlertShows, NewestNotes};
use crate::state::places::Place;
use crate::state::store::{Look as Got, Watch, watch};

const WIDE: f32 = 400.;
const TALLEST: f32 = 0.7;
const AROUND_LIST: f32 = 136.;
const ASKING: f32 = 190.;
const LOST: &str = "Couldn't load notifications.";

type Needs = Rc<dyn Fn(&mut App) -> Option<AnyView>>;

struct Asking(Needs);

impl Global for Asking {}

pub fn needs_with(make: impl Fn(&mut App) -> Option<AnyView> + 'static, cx: &mut App) {
    cx.set_global(Asking(Rc::new(make)));
}

pub fn panel(at: At, window: &mut Window, cx: &mut App) -> u64 {
    let make = cx.try_global::<Asking>().map(|asking| asking.0.clone());
    let needs = make.and_then(|make| make(cx));
    let view = cx.new(|cx| Bell::new(needs, cx));
    layers::panel("Notifications", view, at, WIDE, window, cx)
}

struct Bell {
    notes: Watch<NewestNotes>,
    _alerts: Watch<AlertShows>,
    needs: Option<AnyView>,
    devices: Option<Entity<DeviceCards>>,
    rows: Vec<Shown>,
    at: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Focusable for Bell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Bell {
    fn new(needs: Option<AnyView>, cx: &mut Context<Self>) -> Self {
        let notes = watch(NewestNotes, cx);
        notes.again(cx);
        let devices = needs.is_none().then(|| cx.new(DeviceCards::inside));
        Self {
            notes,
            _alerts: watch(AlertShows, cx),
            needs,
            devices,
            rows: Vec::new(),
            at: 0,
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        if let Some(to) = strip::step(&event.keystroke, self.at, self.rows.len()) {
            cx.stop_propagation();
            self.at = to;
            let headings = self.headings(to);
            self.scroll.scroll_to_item(to + headings);
            return cx.notify();
        }
        let Some(shown) = self.rows.get(self.at).cloned() else { return };
        let place = self.scroll.bounds_for_item(self.at + self.headings(self.at)).unwrap_or(self.scroll.bounds());
        if row::key(&shown, &event.keystroke, At::Under(place), window, cx) {
            cx.stop_propagation();
        }
    }

    fn headings(&self, at: usize) -> usize {
        let new = self.rows.iter().filter(|row| row.new()).count();
        let two = new > 0 && new < self.rows.len();
        if !two {
            0
        } else if at < new {
            1
        } else {
            2
        }
    }

    fn list(&self, look: &Look, window: &Window, cx: &App) -> AnyElement {
        let new = self.rows.iter().filter(|row| row.new()).count();
        let two = new > 0 && new < self.rows.len();
        let heading = |words: &'static str| {
            div().h(u(28.)).pl(u(20.)).pt(u(6.)).tiny_words().text_color(look.muted).child(words).into_any_element()
        };
        let lit = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let mut all = Vec::new();
        for (at, shown) in self.rows.iter().enumerate() {
            if two && at == 0 {
                all.push(heading("New"));
            }
            if two && at == new {
                all.push(heading("Earlier"));
            }
            all.push(row::draw(shown, lit && at == self.at, false, false, cx));
        }
        let one = window.rem_size() / 16.;
        let asks = self.needs.is_some() || self.devices.as_ref().is_some_and(|devices| devices.read(cx).any(cx));
        let most = tallest(window.viewport_size().height / one, asks);
        div()
            .id("bell-list")
            .role(Role::List)
            .aria_label("Notifications")
            .track_focus(&self.focus)
            .tab_index(0)
            .max_h(u(most))
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .children(all)
            .test_support()
            .into_any_element()
    }
}

fn tallest(window: f32, asks: bool) -> f32 {
    let room = window - BAR - 16. - AROUND_LIST - if asks { ASKING } else { 0. };
    (window * TALLEST - AROUND_LIST).min(room).max(120.)
}

pub fn beyond_badge(unread: i64) -> Option<String> {
    (unread > 0 && alerts::badge(unread) != unread.to_string()).then(|| format!("{unread} new"))
}

fn quiet(words: &'static str, look: &Look) -> gpui::Div {
    div().px(u(12.)).py(u(20.)).body_words().text_color(look.muted).child(words)
}

impl Render for Bell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let got = self.notes.look(cx);
        let clock = clock();
        let notes = got.data().cloned();
        self.rows = notes
            .iter()
            .flat_map(|notes| alerts::panel(alerts::rows(&notes.items)))
            .map(|row| Shown::of(&row, &clock))
            .collect();
        self.at = self.at.min(self.rows.len().saturating_sub(1));
        let unread = notes.as_ref().map_or(0, |notes| notes.unread);
        let last = notes.as_ref().map_or(0, |notes| notes.last);
        let body = match (&got, self.rows.is_empty()) {
            (_, false) => self.list(&look, window, cx),
            (Got::Loading, _) => {
                div().p(u(8.)).child(skeleton("bell-waits").rows(row::HEIGHT, (80., 45.), 3)).into_any_element()
            }
            (Got::Failed(_) | Got::Away, _) => quiet(LOST, &look)
                .child(div().pt(u(8.)).flex().child(
                    button("bell-again", "Try again").on_click(cx.listener(|bell, _, _, cx| bell.notes.again(cx))),
                ))
                .into_any_element(),
            _ => quiet(PANEL_EMPTY, &look).into_any_element(),
        };
        let any = !self.rows.is_empty();
        let see = |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            layers::close_all(window, cx);
            nav::open(Place::Notifications, window, cx);
        };
        div()
            .id("bell-panel")
            .when(!any, |all| all.track_focus(&self.focus))
            .on_key_down(cx.listener(Self::key))
            .p(u(8.))
            .flex()
            .flex_col()
            .gap(u(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .pl(u(12.))
                    .min_h(u(44.))
                    .child(div().section_words().text_color(look.text).child("Notifications"))
                    .child(div().pl(u(8.)).flex_1().small_words().text_color(look.air).children(beyond_badge(unread)))
                    .when(unread > 0, |line| {
                        line.child(
                            button("bell-read-all", "Mark all read")
                                .plain()
                                .on_click(move |_, _, cx| send::read(Which::Through(last), cx)),
                        )
                    })
                    .when(any, |line| {
                        line.child(
                            button("bell-clear", "Clear").plain().on_click(move |_, _, cx| send::clear(last, cx)),
                        )
                    }),
            )
            .children(self.needs.clone())
            .children(self.devices.clone())
            .child(body)
            .child(
                div()
                    .pt(u(4.))
                    .border_t_1()
                    .border_color(look.line)
                    .child(button("see-all", SharedString::from("See all")).plain().wide().on_click(see)),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_is_told_only_when_the_bell_cannot() {
        assert_eq!([0, 1, 9].map(beyond_badge), [None, None, None]);
        assert_eq!(beyond_badge(12).as_deref(), Some("12 new"));
    }

    #[test]
    fn see_all_stays_inside_the_window() {
        for window in [600., 700., 860., 1440.] {
            for asks in [false, true] {
                let whole = tallest(window, asks) + AROUND_LIST + if asks { ASKING } else { 0. };
                assert!(whole <= window - BAR, "{window} {asks} {whole}");
            }
        }
    }
}
