use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Bounds, Div, EntityId, FocusHandle, Pixels, ScrollHandle, SharedString, Window, canvas, div,
};

use crate::parts::BAR;
use crate::parts::glide::Glide;

const ABOVE: f32 = BAR + 16.;
const BELOW: f32 = 24.;

#[derive(Clone)]
struct Held {
    around: FocusHandle,
    under: FocusHandle,
    place: Rc<Cell<(f32, f32)>>,
}

#[derive(Clone)]
pub struct Follow {
    scroll: ScrollHandle,
    glide: Glide,
    held: Rc<RefCell<HashMap<SharedString, Held>>>,
}

fn target(top: f32, bottom: f32, seen: f32, height: f32, one: f32) -> Option<f32> {
    let (above, below) = (ABOVE * one, BELOW * one);
    if top < seen + above {
        return Some((top - above).max(0.));
    }
    (bottom > seen + height - below).then(|| (bottom - height + below).min(top - above).max(0.))
}

impl Follow {
    pub fn new(scroll: ScrollHandle, glide: Glide) -> Self {
        Self { scroll, glide, held: Rc::default() }
    }

    pub fn forget(&self) {
        self.held.borrow_mut().clear();
    }

    fn held(&self, key: SharedString, cx: &App) -> Held {
        let made = || Held { around: cx.focus_handle(), under: cx.focus_handle(), place: Rc::default() };
        self.held.borrow_mut().entry(key).or_insert_with(made).clone()
    }

    fn measure(&self, held: &Held) -> impl IntoElement + use<> {
        let (scroll, place) = (self.scroll.clone(), held.place.clone());
        let measured = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
            let from = scroll.bounds().top() + scroll.offset().y;
            place.set((f32::from(bounds.top() - from), f32::from(bounds.bottom() - from)));
        };
        canvas(measured, |_, _, _, _| {}).absolute().inset_0()
    }

    pub fn row(&self, id: impl Into<SharedString>, cx: &App) -> AnyElement {
        let held = self.held(id.into(), cx);
        let under = div().absolute().size_0().track_focus(&held.under);
        div().absolute().inset_0().child(self.measure(&held)).child(under).into_any_element()
    }

    pub fn hold(&self, key: impl Into<SharedString>, child: impl IntoElement, cx: &App) -> Div {
        let held = self.held(key.into(), cx);
        div().relative().track_focus(&held.around).child(self.measure(&held)).child(child)
    }

    pub fn each<R: IntoElement>(follow: Option<&Self>, name: &str, rows: Vec<R>, cx: &App) -> Vec<AnyElement> {
        let Some(follow) = follow else { return rows.into_iter().map(|row| row.into_any_element()).collect() };
        let rows = rows.into_iter().enumerate();
        rows.map(|(at, row)| follow.hold(format!("{name}-{at}"), row, cx).w_full().into_any_element()).collect()
    }

    pub fn show(&self, page: &FocusHandle, view: EntityId, window: &mut Window, cx: &mut App) {
        if !window.last_input_was_keyboard() || page.within_focused(window, cx) || !page.contains_focused(window, cx) {
            return;
        }
        let all: Vec<Held> = self.held.borrow().values().cloned().collect();
        let mut best: Option<(f32, f32)> = None;
        for held in all {
            let (top, bottom) = held.place.get();
            let smaller = best.is_none_or(|(first, last)| bottom - top < last - first);
            if smaller && (held.around.contains_focused(window, cx) || held.under.within_focused(window, cx)) {
                best = Some((top, bottom));
            }
        }
        let Some((top, bottom)) = best else { return };
        let one = f32::from(window.rem_size()) / 16.;
        let (seen, height) = (-f32::from(self.scroll.offset().y), f32::from(self.scroll.bounds().size.height));
        if let Some(to) = target(top, bottom, seen, height, one) {
            self.glide.go(-to, view, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_in_sight_stays_where_it_is() {
        assert_eq!(target(300., 356., 100., 860., 1.), None);
    }

    #[test]
    fn a_row_out_of_sight_comes_just_into_it() {
        assert_eq!(target(1000., 1056., 0., 860., 1.), Some(1056. - 860. + BELOW));
        assert_eq!(target(300., 356., 600., 860., 1.), Some(300. - ABOVE));
        assert_eq!(target(20., 76., 600., 860., 1.), Some(0.));
    }

    #[test]
    fn a_row_taller_than_the_window_shows_its_top() {
        assert_eq!(target(1000., 3000., 0., 860., 1.), Some(1000. - ABOVE));
    }

    #[test]
    fn a_bigger_size_of_everything_keeps_more_room() {
        assert_eq!(target(300., 356., 600., 860., 2.), Some(300. - ABOVE * 2.));
    }
}
