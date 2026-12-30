use gpui::prelude::*;
use gpui::{App, Context, FocusHandle, Focusable, SharedString, Window, div};

use super::Page;
use crate::look::u;
use crate::nav::Spot;
use crate::parts::empty::empty;
use crate::parts::{BAR, Space};
use crate::state::places::Place;

pub struct Later {
    title: SharedString,
    icon: &'static str,
    focus: FocusHandle,
}

impl Later {
    pub fn new(place: &Place, _: Spot, _: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { title: place.title().into(), icon: place.icon(), focus: cx.focus_handle() }
    }
}

impl Focusable for Later {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Later {
    fn changed(&mut self, place: &Place, _: &mut Window, cx: &mut Context<Self>) {
        self.title = place.title().into();
        cx.notify();
    }
}

impl Render for Later {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        div()
            .id("later")
            .track_focus(&self.focus)
            .size_full()
            .pt(u(BAR))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .child(empty(self.icon, self.title.clone()).line("This page isn't built yet."))
    }
}
