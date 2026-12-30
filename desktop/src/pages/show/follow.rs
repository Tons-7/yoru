use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Div, ElementId, EntityId, FocusHandle, MouseButton, Pixels, ScrollHandle, Subscription,
    Window, canvas, div,
};

use super::jump::TALL;
use crate::parts::glide::Glide;
use crate::parts::{BAR, below};

const ABOVE: f32 = BAR + TALL + 8.;
const BELOW: f32 = 16.;

#[derive(Clone)]
pub struct Follow {
    scroll: ScrollHandle,
    glide: Glide,
    page: EntityId,
    root: Rc<Cell<Pixels>>,
}

type Place = Rc<Cell<(Pixels, Pixels)>>;

struct Held {
    focus: FocusHandle,
    place: Place,
    _ear: Subscription,
}

pub fn one(window: &Window) -> f32 {
    f32::from(window.rem_size()) / 16.
}

pub fn target(top: f32, bottom: f32, seen: f32, height: f32) -> Option<f32> {
    let (first, last) = (seen + ABOVE, seen + height - BELOW);
    if top < first {
        return Some((top - ABOVE).max(0.));
    }
    (bottom > last).then(|| (bottom - height + BELOW).min(top - ABOVE).max(0.))
}

impl Follow {
    pub fn new(scroll: ScrollHandle, glide: Glide, page: EntityId) -> Self {
        Self { scroll, glide, page, root: Rc::default() }
    }

    pub fn root(&self) -> impl IntoElement + use<> {
        let root = self.root.clone();
        canvas(move |bounds, _, _| root.set(bounds.top()), |_, _, _, _| {}).absolute().top_0().left_0().w_full().h_0()
    }

    pub fn inside(&self, bounds: Bounds<Pixels>) -> (Pixels, Pixels) {
        (bounds.top() - self.root.get(), bounds.bottom() - self.root.get())
    }

    pub fn show(&self, (top, bottom): (Pixels, Pixels), window: &mut Window, cx: &mut App) {
        if !window.last_input_was_keyboard() {
            return;
        }
        let one = one(window);
        let part = |length: Pixels| f32::from(length) / one;
        let seen = part(-self.scroll.offset().y);
        let height = part(self.scroll.bounds().size.height) - below(cx);
        if let Some(to) = target(part(top), part(bottom), seen, height) {
            self.glide.go(-to * one, self.page, window, cx);
        }
    }

    pub fn hold(&self, id: impl Into<ElementId>, child: impl IntoElement, window: &mut Window, cx: &mut App) -> Div {
        let own = self.clone();
        let held = window.use_keyed_state(id, cx, move |window, cx| {
            let (focus, place) = (cx.focus_handle(), Place::default());
            let ear = cx.on_focus_in(&focus, window, move |held: &mut Held, window, cx| {
                own.show(held.place.get(), window, cx);
            });
            Held { focus, place, _ear: ear }
        });
        let (focus, place) = held.read_with(cx, |held, _| (held.focus.clone(), held.place.clone()));
        let own = self.clone();
        let child: AnyElement = child.into_any_element();
        div()
            .relative()
            .track_focus(&focus)
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(canvas(move |bounds, _, _| place.set(own.inside(bounds)), |_, _, _, _| {}).absolute().inset_0())
            .child(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_in_sight_stays_where_it_is() {
        assert_eq!(target(300., 400., 100., 860.), None);
        assert_eq!(target(1000., 1200., 800., 860.), None);
    }

    #[test]
    fn what_is_hidden_comes_just_into_sight() {
        assert_eq!(target(1000., 1200., 0., 860.), Some(356.));
        assert_eq!(target(300., 400., 600., 860.), Some(200.));
        assert_eq!(target(0., 370., 600., 860.), Some(0.));
    }

    #[test]
    fn what_is_taller_than_the_window_shows_its_top() {
        assert_eq!(target(1000., 3000., 0., 860.), Some(900.));
    }
}
