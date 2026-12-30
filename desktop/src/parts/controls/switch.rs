use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, ElementId, Entity, Role, SharedString, Window, div, transparent_black};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::motion::{Transition, transition};

use super::super::{TARGET, ring, tip};
use super::{Did, kept};
use crate::look::{self, u};

const TIME: Duration = Duration::from_millis(120);
const KNOB: f32 = 16.;
const WAY: f32 = 20.;

pub struct Track {
    on: bool,
}

pub fn track(id: impl Into<ElementId>, on: bool, window: &mut Window, cx: &mut App) -> Entity<Track> {
    let track = kept(id, window, cx, |_, _| Track { on });
    track.update(cx, |track, _| track.on = on);
    track
}

impl Render for Track {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let policy = Transition::new(TIME).ease(|part| 1. - (1. - part).powi(3));
        let place = transition("knob", if self.on { 1_f32 } else { 0. }, policy, window, cx);
        let look = look::of(cx);
        let (fill, edge, knob) = if self.on {
            (look.accent, look.accent, look.on_accent)
        } else {
            (transparent_black(), look.edge, look.body)
        };
        div()
            .relative()
            .flex_none()
            .w(u(44.))
            .h(u(24.))
            .rounded_full()
            .border_1()
            .border_color(edge)
            .bg(fill)
            .child(div().absolute().top(u(3.)).left(u(3. + WAY * place)).size(u(KNOB)).rounded_full().bg(knob))
    }
}

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    name: SharedString,
    on: bool,
    busy: bool,
    off: Option<SharedString>,
    change: Option<Did<bool>>,
}

pub fn switch(id: impl Into<ElementId>, name: impl Into<SharedString>, on: bool) -> Switch {
    Switch { id: id.into(), name: name.into(), on, busy: false, off: None, change: None }
}

impl Switch {
    pub fn busy(self, busy: bool) -> Self {
        Self { busy, ..self }
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn on_change(self, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        Self { change: Some(Rc::new(change)), ..self }
    }
}

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let track = track(self.id.clone(), self.on, window, cx);
        let ring = ring(look::of(cx));
        let still = self.busy || self.off.is_some();
        let next = !self.on;
        div()
            .id(self.id)
            .role(Role::Switch)
            .aria_label(self.name)
            .aria_toggled(self.on.into())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(u(TARGET))
            .rounded(u(12.))
            .focus_visible(move |whole| whole.shadow(ring))
            .when(still, |whole| whole.aria_disabled(true).opacity(0.4))
            .when(!still, |whole| whole.cursor_pointer())
            .when_some(self.off.filter(|why| !why.is_empty()), |whole, why| whole.tooltip(tip(why)))
            .when_some(self.change.filter(|_| !still), |whole, change| {
                whole.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    change(next, window, cx);
                })
            })
            .child(track)
            .test_support()
    }
}
