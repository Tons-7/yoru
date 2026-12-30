use std::sync::Arc;

use gpui::prelude::*;
use gpui::{App, Context, KeyDownEvent, Window, div};

use super::bits::{NOT_LOADED, failed, head, padded};
use super::covers;
use super::jump::There;
use super::rail::Rail;
use crate::look::u;
use crate::parts::Space;
use crate::parts::controls::skeleton;
use crate::rules::show::{alike_title, new_to_you};
use crate::server::browse::Like;
use crate::state::fetching::LikeThis;
use crate::state::store::{Look, Watch, watch};

const MOST: i64 = 18;

pub struct Alike {
    id: i64,
    told: Option<Watch<LikeThis>>,
    rail: Rail,
}

pub fn there(id: i64, look: &Look<Like>) -> There {
    match look {
        _ if id <= 0 => There::No,
        Look::Loading => There::Coming,
        Look::Shown(told) | Look::Old(told, _) if new_to_you(&told.items).is_empty() => There::No,
        Look::Shown(_) | Look::Old(..) => There::Yes,
        Look::Failed(_) | Look::Away => There::Failed,
    }
}

impl Alike {
    pub fn new(id: i64, cx: &mut Context<Self>) -> Self {
        Self { id, told: None, rail: Rail::new(cx) }
    }

    pub fn near(&mut self, cx: &mut Context<Self>) {
        if self.told.is_none() && self.id > 0 {
            self.told = Some(watch(LikeThis(self.id, MOST), cx));
            cx.notify();
        }
    }

    pub fn refresh(&self, cx: &mut Context<Self>) {
        if let Some(told) = &self.told {
            told.again(cx);
        }
    }

    fn look(&self, cx: &App) -> Look<Like> {
        self.told.as_ref().map_or(Look::Loading, |told| told.look(cx))
    }

    fn told(&self, cx: &App) -> Option<Arc<Like>> {
        self.look(cx).data().cloned()
    }

    pub fn there(&self, cx: &App) -> There {
        there(self.id, &self.look(cx))
    }

    pub fn title(&self, cx: &App) -> &'static str {
        self.told(cx).map_or(alike_title(""), |told| alike_title(&told.source))
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.rail.key(event, cx.entity_id(), window, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let Some(told) = self.told(cx) else { return };
        let show = new_to_you(&told.items).get(self.rail.at).map(|card| covers::alike(card));
        if let Some(show) = show {
            covers::key(show, event, window, cx);
        }
    }
}

impl Render for Alike {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let title = self.title(cx);
        let whole = div();
        match self.there(cx) {
            There::No => return whole,
            There::Coming => {
                let cut = covers::cut(space, usize::MAX);
                let grey = skeleton("alike-grey").covers(cut.card, cut.whole + 1).one_line();
                return whole
                    .child(head(title, "", div(), space, cx))
                    .child(padded(space).pr_0().py(u(4.)).overflow_hidden().child(grey));
            }
            There::Failed => {
                let view = cx.entity();
                let again = move |cx: &mut App| view.update(cx, |alike, cx| alike.refresh(cx));
                return whole.child(head(title, "", div(), space, cx)).child(failed(
                    "alike-again",
                    NOT_LOADED,
                    again,
                    space,
                    cx,
                ));
            }
            There::Yes => {}
        }
        let Some(told) = self.told(cx) else { return whole };
        let cards = new_to_you(&told.items);
        let cut = covers::cut(space, cards.len());
        self.rail.fill(cards.len());
        let rail = self.rail.clone();
        let tools = rail.arrows(window, cx);
        let row =
            rail.draw(title, cut, Self::key, |at, on, _, cx| covers::of_card(cards[at], cut.card, on, cx), window, cx);
        whole.child(head(title, "", tools, space, cx)).child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::browse::Card;

    #[test]
    fn a_row_without_a_new_show_is_left_out() {
        let with = |items: Vec<Card>| Look::Shown(Arc::new(Like { items, ..Like::default() }));
        assert_eq!(there(5, &with(Vec::new())), There::No);
        assert_eq!(there(5, &with(vec![Card { id: 7, ..Card::default() }])), There::Yes);
        assert_eq!(there(-5, &with(vec![Card { id: 7, ..Card::default() }])), There::No);
        assert_eq!(there(5, &Look::Away), There::Failed);
    }
}
