#![allow(dead_code)]

pub mod browse;
pub mod downloads;
pub mod episodes;
pub mod history;
pub mod home;
pub mod library;
pub mod local;
pub mod notices;
pub mod people;
pub mod schedule;
pub mod search;
pub mod settings;
pub mod setup;
pub mod show;
pub mod statistics;

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyView, App, Context, Entity, FocusHandle, Focusable, Window};

use crate::nav::Spot;
use crate::parts::glide::Glide;
use crate::state::places::Place;

pub trait Page: Render + Focusable {
    fn changed(&mut self, _: &Place, _: &mut Window, _: &mut Context<Self>) {}

    fn shown_again(&mut self, _: &Place, _: &mut Window, _: &mut Context<Self>) {}

    fn refresh(&mut self, _: &mut Window, _: &mut Context<Self>) {}

    fn ready(&self, _: &App) -> bool {
        true
    }

    fn to_top(&mut self, _: &mut Window, _: &mut Context<Self>) -> bool {
        false
    }

    fn rolls(&self) -> Vec<Glide> {
        Vec::new()
    }

    fn to_end(&mut self, bottom: bool, window: &mut Window, cx: &mut Context<Self>) {
        let to = if bottom { f32::MIN } else { 0. };
        for glide in self.rolls() {
            glide.far(to, cx.entity_id(), window, cx);
        }
    }
}

enum Ask<'a> {
    Changed(&'a Place),
    ShownAgain(&'a Place),
    Refresh,
    ToTop,
    ToEnd(bool),
}

type Asking = Rc<dyn Fn(Ask, &mut Window, &mut App) -> bool>;
type Rolls = Rc<dyn Fn(&App) -> Vec<Glide>>;
type Ready = Rc<dyn Fn(&App) -> bool>;

#[derive(Clone)]
pub struct Living {
    view: AnyView,
    focus: FocusHandle,
    ask: Asking,
    rolls: Rolls,
    ready: Ready,
}

impl Living {
    pub fn new<P: Page>(page: Entity<P>, cx: &App) -> Self {
        let focus = page.focus_handle(cx);
        let asked = page.clone();
        let ask = move |ask: Ask, window: &mut Window, cx: &mut App| {
            asked.update(cx, |page, cx| match ask {
                Ask::Changed(place) => {
                    page.changed(place, window, cx);
                    true
                }
                Ask::ShownAgain(place) => {
                    page.shown_again(place, window, cx);
                    true
                }
                Ask::Refresh => {
                    page.refresh(window, cx);
                    true
                }
                Ask::ToTop => page.to_top(window, cx),
                Ask::ToEnd(bottom) => {
                    page.to_end(bottom, window, cx);
                    true
                }
            })
        };
        let (seen, here) = (page.clone(), page.clone());
        Self {
            view: page.into(),
            focus,
            ask: Rc::new(ask),
            rolls: Rc::new(move |cx| seen.read(cx).rolls()),
            ready: Rc::new(move |cx| here.read(cx).ready(cx)),
        }
    }

    pub fn ready(&self, cx: &App) -> bool {
        (self.ready)(cx)
    }

    pub fn view(&self) -> AnyView {
        self.view.clone()
    }

    pub fn focus(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }

    pub fn changed(&self, place: &Place, window: &mut Window, cx: &mut App) {
        (self.ask)(Ask::Changed(place), window, cx);
    }

    pub fn shown_again(&self, place: &Place, window: &mut Window, cx: &mut App) {
        (self.ask)(Ask::ShownAgain(place), window, cx);
    }

    pub fn refresh(&self, window: &mut Window, cx: &mut App) {
        (self.ask)(Ask::Refresh, window, cx);
    }

    pub fn to_top(&self, window: &mut Window, cx: &mut App) -> bool {
        (self.ask)(Ask::ToTop, window, cx)
    }

    pub fn to_end(&self, bottom: bool, window: &mut Window, cx: &mut App) {
        (self.ask)(Ask::ToEnd(bottom), window, cx);
    }

    pub fn rolls(&self, cx: &App) -> Vec<Glide> {
        (self.rolls)(cx)
    }
}

pub fn make(place: &Place, spot: Spot, window: &mut Window, cx: &mut App) -> Living {
    macro_rules! page {
        ($kind:ty) => {{
            let page = cx.new(|cx| <$kind>::new(place, spot, window, cx));
            Living::new(page, cx)
        }};
    }
    match place {
        Place::Home => page!(home::Home),
        Place::Show(_) => page!(show::Show),
        Place::Watch(watch) => make(&Place::Show(watch.show), spot, window, cx),
        Place::Browse(_) => page!(browse::Browse),
        Place::Schedule(_) => page!(schedule::Schedule),
        Place::Library(_) => page!(library::Library),
        Place::History(_) => page!(history::History),
        Place::Local(_) => page!(local::LocalFiles),
        Place::Statistics => page!(statistics::Statistics),
        Place::Downloads(_) => page!(downloads::Downloads),
        Place::Notifications => page!(notices::Notifications),
        Place::Settings(_) => page!(settings::Settings),
        Place::Setup(_) => page!(setup::Setup),
        Place::Person(_) | Place::Character(_) => page!(people::People),
    }
}
