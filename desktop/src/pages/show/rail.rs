use std::cell::Cell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Context, Div, EntityId, FocusHandle, KeyDownEvent, Role, ScrollHandle, SharedString, Window,
    div, point, px,
};
use gpui_kit::TestSupportExt as _;

use super::follow::one;
use crate::look::u;
use crate::parts::button::icon_button;
use crate::parts::glide::Glide;
use crate::parts::{Space, TARGET, on_phone};

pub const GAP: f32 = 16.;
const AHEAD: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    pub card: f32,
    pub whole: usize,
}

impl Cut {
    pub fn fixed(card: f32, space: Space) -> Self {
        Self { card, whole: (((space.content + GAP) / (card + GAP)).floor() as usize).max(1) }
    }

    fn step(self) -> f32 {
        self.card + GAP
    }
}

#[derive(Clone)]
pub struct Rail {
    pub at: usize,
    count: usize,
    pub focus: FocusHandle,
    scroll: ScrollHandle,
    glide: Glide,
    cut: Rc<Cell<Cut>>,
    start: Rc<Cell<Option<Start>>>,
}

#[derive(Clone, Copy)]
enum Start {
    Middle(usize),
    Kept(usize, f32),
}

pub fn middle(at: usize, cut: Cut, content: f32) -> f32 {
    (at as f32 * cut.step() + cut.card / 2. - content / 2.).max(0.)
}

pub fn kept(at: usize, seen: f32, cut: Cut, content: f32) -> f32 {
    let place = at as f32 * cut.step();
    seen.max(place + cut.card - content).min(place).max(0.)
}

impl Rail {
    pub fn new(cx: &mut App) -> Self {
        let scroll = ScrollHandle::new();
        Self {
            at: 0,
            count: 0,
            focus: cx.focus_handle().tab_stop(true),
            glide: Glide::new(scroll.clone(), Axis::Horizontal),
            scroll,
            cut: Rc::new(Cell::new(Cut { card: 1., whole: 1 })),
            start: Rc::default(),
        }
    }

    pub fn fill(&mut self, count: usize) {
        self.count = count;
        self.at = self.at.min(count.saturating_sub(1));
    }

    pub fn centre(&mut self, at: usize) {
        self.at = at;
        self.start.set(Some(Start::Middle(at)));
    }

    pub fn keep(&mut self, at: usize, seen: f32) {
        self.at = at;
        self.start.set(Some(Start::Kept(at, seen)));
    }

    pub fn to_start(&mut self) {
        self.at = 0;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub fn seen(&self, window: &Window) -> f32 {
        -f32::from(self.scroll.offset().x) / one(window)
    }

    fn go(&self, to: f32, view: EntityId, window: &mut Window, cx: &mut App) {
        self.glide.go(-to.max(0.) * one(window), view, window, cx);
    }

    pub fn page(&self, ahead: bool, view: EntityId, window: &mut Window, cx: &mut App) {
        let cut = self.cut.get();
        let first = (self.seen(window) / cut.step()).round();
        let by = cut.whole.max(1) as f32;
        self.go((if ahead { first + by } else { first - by }) * cut.step(), view, window, cx);
    }

    pub fn key(&mut self, event: &KeyDownEvent, view: EntityId, window: &mut Window, cx: &mut App) -> bool {
        if event.keystroke.modifiers.modified() || self.count == 0 {
            return false;
        }
        let last = self.count - 1;
        self.at = match event.keystroke.key.as_str() {
            "left" => self.at.saturating_sub(1),
            "right" => (self.at + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return false,
        };
        let cut = self.cut.get();
        let (seen, place) = (self.seen(window), self.at as f32 * cut.step());
        let wide = cut.whole as f32 * cut.step();
        if place < seen {
            self.go(place, view, window, cx);
        } else if place + cut.step() > seen + wide + 1. {
            self.go(place + cut.step() - wide, view, window, cx);
        }
        true
    }

    fn ends(&self, space: Space, window: &Window) -> (bool, bool) {
        let seen = self.seen(window);
        let whole = self.cut.get().step() * self.count as f32 - GAP;
        (seen > 1., seen + space.content < whole - 1.)
    }

    pub fn arrows<V: 'static>(&self, window: &Window, cx: &mut Context<V>) -> Div {
        let (before, after) = self.ends(Space::of(window), window);
        let view = cx.entity_id();
        let arrow = |id, sign, name, there: bool, ahead: bool| {
            let rail = self.clone();
            icon_button(id, sign, name)
                .off((!there).then(SharedString::default))
                .on_click(move |_, window, cx| rail.page(ahead, view, window, cx))
        };
        let both = div().flex().flex_none().min_h(u(TARGET));
        if on_phone() || !before && !after {
            return both;
        }
        both.mr(u(-12.)).child(arrow("earlier", "chevron-left", "Earlier in this row", before, false)).child(arrow(
            "later",
            "chevron-right",
            "Later in this row",
            after,
            true,
        ))
    }

    pub fn draw<V: 'static>(
        &self,
        name: impl Into<SharedString>,
        cut: Cut,
        key: fn(&mut V, &KeyDownEvent, &mut Window, &mut Context<V>),
        mut card: impl FnMut(usize, bool, &mut Window, &mut Context<V>) -> AnyElement,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let space = Space::of(window);
        self.cut.set(cut);
        if let Some(start) = self.start.take() {
            let from = match start {
                Start::Middle(at) => middle(at, cut, space.content),
                Start::Kept(at, seen) => kept(at, seen, cut, space.content),
            };
            self.scroll.set_offset(point(px(-from * one(window)), px(0.)));
        }
        let first = ((self.seen(window) / cut.step()).floor().max(0.) as usize).saturating_sub(AHEAD);
        let last = (first + cut.whole + 2 * AHEAD + 2).min(self.count);
        let focused = self.focus.is_focused(window);
        let cards: Vec<AnyElement> =
            (first.min(last)..last).map(|at| card(at, focused && at == self.at, window, cx)).collect();
        let (left, side) = (space.left(), space.class.side());
        div()
            .id("rail")
            .role(Role::List)
            .aria_label(name.into())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |view, event, window, cx| key(view, event, window, cx)))
            .relative()
            .child(
                div()
                    .id("moving")
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .py(u(4.))
                    .child(
                        div()
                            .w(u(cut.step() * self.count as f32 - GAP + left + side))
                            .pl(u(left + first as f32 * cut.step()))
                            .flex()
                            .items_start()
                            .gap(u(GAP))
                            .children(cards),
                    ),
            )
            .child(self.glide.wheel())
            .child(self.glide.bar(left, side))
            .test_support()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_one_stands_in_the_middle() {
        let cut = Cut { card: 220., whole: 5 };
        assert_eq!(middle(0, cut, 1200.), 0.);
        assert_eq!(middle(10, cut, 1200.), 1870.);
    }

    #[test]
    fn a_kept_row_moves_only_for_a_card_that_is_cut_off() {
        let cut = Cut { card: 220., whole: 5 };
        assert_eq!(kept(5, 900., cut, 1200.), 900.);
        assert_eq!(kept(3, 900., cut, 1200.), 708.);
        assert_eq!(kept(9, 900., cut, 1200.), 1144.);
        assert_eq!(kept(0, 0., cut, 1200.), 0.);
    }

    #[test]
    fn whole_cards_are_counted_with_their_gaps() {
        assert_eq!(Cut::fixed(116., Space::new(1360., 860.)).whole, 9);
        assert_eq!(Cut::fixed(900., Space::new(900., 700.)).whole, 1);
    }
}
