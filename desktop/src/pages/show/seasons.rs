use std::sync::Arc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Context, Entity, KeyDownEvent, MouseButton, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::bits::{aside, bone, failed, go, head, padded};
use super::jump::There;
use super::rail::{Cut, Rail};
use super::whole::Whole;
use crate::actions::{self, Show, Thing};
use crate::images::picture;
use crate::look::{self, Class, Words, u};
use crate::nav;
use crate::parts::layers::At;
use crate::parts::{Space, icon, ring_inside, tip};
use crate::rules::show::Tile;
use crate::server::shows::{Franchise, Season};
use crate::state::places::Place;
use crate::state::store::Look;

const NOT_LOADED: &str = "The seasons couldn't be loaded.";
const LEAST: usize = 2;

pub struct Seasons {
    whole: Entity<Whole>,
    rail: Rail,
    centred: bool,
}

pub fn there(id: i64, look: &Look<Franchise>, count: impl Fn(&Franchise) -> bool) -> There {
    match look {
        _ if id <= 0 => There::No,
        Look::Loading => There::Coming,
        Look::Shown(told) | Look::Old(told, _) if count(told) => There::Yes,
        Look::Shown(_) | Look::Old(..) => There::No,
        Look::Failed(_) | Look::Away => There::Failed,
    }
}

fn thing(season: &Season) -> Thing {
    Show::from(season).spot("season").into()
}

fn size(space: Space) -> (f32, f32) {
    match space.class {
        Class::S | Class::M => (240., 72.),
        Class::L => (280., 76.),
        Class::XL => (320., 84.),
    }
}

fn tile(season: &Season, own: bool, ringed: bool, (width, height): (f32, f32), cx: &App) -> AnyElement {
    let look = look::of(cx);
    let told = Tile::of(season);
    let place = Place::Show(season.id);
    let (over, ring) = (look.hover_row, ring_inside(look));
    let spoken: Vec<&str> = [told.name.as_str(), &told.line, &told.state, if own { "this one" } else { "" }]
        .into_iter()
        .filter(|words| !words.is_empty())
        .collect();
    let right = thing(season);
    let state = if told.done { look.good } else { look.accent_text };
    div()
        .id(("season", season.id as u64))
        .role(Role::Link)
        .aria_label(SharedString::from(spoken.join(", ")))
        .w(u(width))
        .h(u(height))
        .flex_none()
        .p(u(4.))
        .flex()
        .items_center()
        .gap(u(10.))
        .rounded(u(10.))
        .border_2()
        .border_color(if own { look.accent } else { look.card })
        .bg(look.card)
        .cursor_pointer()
        .hover(move |it| it.bg(over))
        .when(ringed, |it| it.shadow(ring))
        .tooltip(tip(told.name.clone()))
        .on_click(go(place.clone()))
        .on_aux_click(aside(place))
        .on_mouse_down(MouseButton::Right, move |event, window, cx| {
            cx.stop_propagation();
            actions::open_menu(&right, At::Point(event.position), window, cx);
        })
        .child(
            picture(season.cover.clone().map(SharedString::from))
                .w(u((height - 12.) * 2. / 3.))
                .h(u(height - 12.))
                .flex_none()
                .rounded(u(6.)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().label_words().text_color(look.text).truncate().child(told.name.clone()))
                .child(div().tiny_words().text_color(look.muted).truncate().child(told.line.clone()))
                .when(!told.state.is_empty(), |words| {
                    words.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(u(4.))
                            .tiny_words()
                            .text_color(state)
                            .when(told.done, |it| it.child(icon("check").size(u(12.)).text_color(state)))
                            .child(told.state.clone()),
                    )
                }),
        )
        .test_support()
        .into_any_element()
}

impl Seasons {
    pub fn new(whole: Entity<Whole>, cx: &mut Context<Self>) -> Self {
        cx.observe(&whole, |_, _, cx| cx.notify()).detach();
        Self { whole, rail: Rail::new(cx), centred: false }
    }

    pub fn there(&self, cx: &App) -> There {
        let whole = self.whole.read(cx);
        there(whole.id, &whole.seasons(cx), |told| told.seasons.len() >= LEAST)
    }

    fn told(&self, cx: &App) -> Option<Arc<Franchise>> {
        self.whole.read(cx).seasons(cx).data().cloned()
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.rail.key(event, cx.entity_id(), window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(season) = self.told(cx).and_then(|told| told.seasons.get(self.rail.at).cloned()) else { return };
        let enter = event.keystroke.key == "enter" && !event.keystroke.modifiers.modified();
        if enter && season.id != self.whole.read(cx).id {
            nav::open(Place::Show(season.id), window, cx);
            cx.stop_propagation();
        } else if enter || actions::key(&thing(&season), &event.keystroke, window, cx) {
            cx.stop_propagation();
        }
    }
}

impl Render for Seasons {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let size = size(space);
        let Some(told) = self.told(cx) else {
            let whole = self.whole.clone();
            return div().child(match self.there(cx) {
                There::Failed => failed(
                    "seasons-again",
                    NOT_LOADED,
                    move |cx| whole.update(cx, |whole, cx| whole.seasons_again(cx)),
                    space,
                    cx,
                ),
                _ => padded(space).child(bone(0., 0., cx)),
            });
        };
        let own = self.whole.read(cx).id;
        self.rail.fill(told.seasons.len());
        if !std::mem::replace(&mut self.centred, true) {
            self.rail.centre(told.seasons.iter().position(|season| season.id == own).unwrap_or(0));
        }
        let rail = self.rail.clone();
        let tools = rail.arrows(window, cx);
        let row = rail.draw(
            "Seasons",
            Cut::fixed(size.0, space),
            Self::key,
            |at, on, window, cx| {
                let season = &told.seasons[at];
                tile(season, season.id == own, on && window.last_input_was_keyboard(), size, cx)
            },
            window,
            cx,
        );
        div().child(head("Seasons", "", tools, space, cx)).child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_show_without_other_seasons_has_no_row() {
        let two = |told: &Franchise| told.seasons.len() >= LEAST;
        let with = |count: usize| {
            Look::Shown(Arc::new(Franchise { seasons: vec![Season::default(); count], ..Franchise::default() }))
        };
        assert_eq!(there(5, &with(1), two), There::No);
        assert_eq!(there(5, &with(2), two), There::Yes);
        assert_eq!(there(-5, &with(2), two), There::No);
        assert_eq!(there(5, &Look::Loading, two), There::Coming);
        assert_eq!(there(5, &Look::Away, two), There::Failed);
    }
}
