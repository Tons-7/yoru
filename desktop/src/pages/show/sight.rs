use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{Context, DispatchPhase, MouseDownEvent, ScrollEvent, ScrollHandle, WeakEntity, Window, canvas, div};

use super::Show;
use super::follow::{Follow, one};
use super::jump::{Part, Seen, Sight as View, TALL};
use crate::nav;
use crate::parts::{BAR, EDGE};

const LINE: f32 = BAR + TALL + 40.;
pub const MOVED: f32 = 8.;
const ROOM: f32 = 16.;

#[derive(Clone, Default)]
pub struct Marks(Rc<[Cell<Option<f32>>; Part::SHOW.len()]>);

impl Marks {
    pub fn top(&self, part: Part) -> Option<f32> {
        self.0[part as usize].get()
    }

    pub fn mark(&self, part: Part, follow: Follow, page: WeakEntity<Show>) -> impl IntoElement + use<> {
        let marks = self.clone();
        let measure = move |bounds, window: &mut Window, cx: &mut gpui::App| {
            let top = f32::from(follow.inside(bounds).0) / one(window);
            let before = marks.0[part as usize].replace(Some(top));
            if before.is_some_and(|before| (before - top).abs() < 0.5) {
                return;
            }
            let by = before.map_or(0., |before| top - before);
            window.defer(cx, move |window, cx| {
                page.update(cx, |show, cx| {
                    show.moved(part, by, window, cx);
                    show.sight.update(cx, |_, cx| cx.notify());
                })
                .ok();
            });
        };
        canvas(measure, |_, _, _, _| {}).absolute().top_0().left_0().w_full().h_0()
    }
}

pub struct Sight {
    page: WeakEntity<Show>,
    scroll: ScrollHandle,
    marks: Marks,
    parts: Vec<Part>,
    after: f32,
    told: Option<(Seen, f32)>,
}

impl Sight {
    pub fn new(page: WeakEntity<Show>, scroll: ScrollHandle, marks: Marks) -> Self {
        Self { page, scroll, marks, parts: Vec::new(), after: 0., told: None }
    }

    pub fn lay(&mut self, parts: Vec<Part>, after: f32, cx: &mut Context<Self>) {
        if self.parts != parts || self.after != after {
            (self.parts, self.after, self.told) = (parts, after, None);
            cx.notify();
        }
    }

    fn look(&self, window: &Window) -> (Seen, f32) {
        let one = one(window);
        let offset = -f32::from(self.scroll.offset().y) / one;
        let most = f32::from(self.scroll.max_offset().y) / one;
        let tops: Vec<(Part, f32)> =
            self.parts.iter().filter_map(|part| Some((*part, self.marks.top(*part)? - offset))).collect();
        let first = self.parts.first().and_then(|part| self.marks.top(*part));
        let after = first.map_or(self.after, |top| (top - ROOM).max(self.after));
        let view = View {
            line: LINE,
            bottom: f32::from(window.viewport_size().height) / one,
            at_end: offset > most - EDGE,
            stuck: offset > after - BAR - TALL,
        };
        (Seen::of(&tops, view), offset)
    }
}

impl Render for Sight {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (seen, offset) = self.look(window);
        let new = self.told.as_ref().is_none_or(|(old, at)| *old != seen || (at - offset).abs() > 0.5);
        if new {
            self.told = Some((seen.clone(), offset));
            let page = self.page.clone();
            cx.defer(move |cx| {
                page.update(cx, |show, cx| {
                    show.spot.top(nav::Top { stage: true, scrolled: offset > MOVED }, cx);
                    show.sees(seen, offset, cx);
                })
                .ok();
            });
        }
        let page = self.page.clone();
        let hear = move |_, (), window: &mut Window, _: &mut gpui::App| {
            let (wheel, mouse) = (page.clone(), page.clone());
            window.on_mouse_event(move |_: &ScrollEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    wheel.update(cx, |show, _| show.hand_moved()).ok();
                }
            });
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    mouse.update(cx, |show, _| show.hand_moved()).ok();
                }
            });
        };
        div().absolute().size_0().child(canvas(|_, _, _| (), hear).size_0())
    }
}
