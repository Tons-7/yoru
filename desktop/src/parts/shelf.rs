use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, ClickEvent, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Keystroke, Pixels,
    Role, ScrollHandle, SharedString, Window, div, point, px,
};
use gpui_kit::TestSupportExt as _;

use super::button::{Button, button, icon_button};
use super::card::{cover_height, wide_height};
use super::controls::skeleton;
use super::glide::Glide;
use super::layers::{self, At};
use super::menu::Item;
use super::{Space, icon, on_phone, ring};
use crate::look::{self, Look, Words, u};

const GAP: f32 = 16.;
const HEAD: f32 = 44.;
const UNDER_HEAD: f32 = 8.;
const AROUND: f32 = 4.;
const AHEAD: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cards {
    Covers,
    Wide,
    Fixed(u16),
}

impl Cards {
    pub fn whole(self, space: Space) -> usize {
        use crate::look::Class::{L, M, S, XL};
        match (self, space.class) {
            (Self::Fixed(width), _) => ((space.content / (f32::from(width) + GAP)).floor() as usize).max(1),
            (Self::Wide, S) => 1 + usize::from(space.content >= 440.),
            (Self::Wide, M) => 3,
            (Self::Wide, L) => 4 + usize::from(space.page >= 1500.),
            (Self::Wide, XL) => 7,
            (Self::Covers, S) => 2 + usize::from(space.content >= 440.),
            (Self::Covers, M) => 4,
            (Self::Covers, L) => 6 + 2 * usize::from(space.page >= 1500.),
            (Self::Covers, XL) => 11,
        }
    }

    pub fn width(self, space: Space) -> f32 {
        match self {
            Self::Fixed(width) => f32::from(width),
            _ => {
                let whole = self.whole(space) as f32;
                (space.content - GAP * whole) / (whole + 0.5)
            }
        }
    }

    fn height(self, width: f32) -> f32 {
        if self == Self::Wide { wide_height(width) } else { cover_height(width) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pressed {
    Open(usize),
    Key(usize, SharedString),
}

type Draw = Rc<dyn Fn(usize, f32, bool, &mut Window, &mut App) -> AnyElement>;
type Run = Rc<dyn Fn(&mut Window, &mut App)>;
type Menu = Rc<dyn Fn(&mut Window, &mut App) -> Vec<Item>>;
type Keys = Rc<dyn Fn(usize, &Keystroke, &mut Window, &mut App) -> bool>;
type Tall = Rc<dyn Fn(f32) -> f32>;

#[derive(Clone)]
enum State {
    Waiting,
    Full,
    Failed(Run),
}

pub struct Shelf {
    name: SharedString,
    note: SharedString,
    cards: Cards,
    count: usize,
    at: usize,
    state: State,
    draw: Draw,
    heading: Option<Run>,
    extra: Option<Rc<dyn Fn() -> Button>>,
    menu: Option<Menu>,
    keys: Option<Keys>,
    tall: Tall,
    scroll: ScrollHandle,
    glide: Glide,
    focus: FocusHandle,
    step: f32,
    drawn: f32,
    land: Option<usize>,
}

impl EventEmitter<Pressed> for Shelf {}

impl Focusable for Shelf {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Shelf {
    pub fn new(
        name: impl Into<SharedString>,
        cards: Cards,
        draw: impl Fn(usize, f32, bool, &mut Window, &mut App) -> AnyElement + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let scroll = ScrollHandle::new();
        Self {
            name: name.into(),
            note: SharedString::default(),
            cards,
            count: 0,
            at: 0,
            state: State::Waiting,
            draw: Rc::new(draw),
            heading: None,
            extra: None,
            menu: None,
            keys: None,
            tall: Rc::new(move |width| cards.height(width)),
            glide: Glide::new(scroll.clone(), Axis::Horizontal),
            scroll,
            focus: cx.focus_handle().tab_stop(true),
            step: 1.,
            drawn: 0.,
            land: None,
        }
    }

    pub fn opens(mut self, open: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.heading = Some(Rc::new(open));
        self
    }

    pub fn button(mut self, button: impl Fn() -> Button + 'static) -> Self {
        self.extra = Some(Rc::new(button));
        self
    }

    pub fn menu(mut self, menu: impl Fn(&mut Window, &mut App) -> Vec<Item> + 'static) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    pub fn keys(mut self, keys: impl Fn(usize, &Keystroke, &mut Window, &mut App) -> bool + 'static) -> Self {
        self.keys = Some(Rc::new(keys));
        self
    }

    pub fn card_height(mut self, tall: impl Fn(f32) -> f32 + 'static) -> Self {
        self.tall = Rc::new(tall);
        self
    }

    pub fn fill(&mut self, count: usize, cx: &mut Context<Self>) {
        self.state = State::Full;
        self.count = count;
        self.at = self.at.min(count.saturating_sub(1));
        cx.notify();
    }

    pub fn wait(&mut self, cx: &mut Context<Self>) {
        self.state = State::Waiting;
        cx.notify();
    }

    pub fn fail(&mut self, again: impl Fn(&mut Window, &mut App) + 'static, cx: &mut Context<Self>) {
        self.state = State::Failed(Rc::new(again));
        cx.notify();
    }

    pub fn say(&mut self, note: impl Into<SharedString>, cx: &mut Context<Self>) {
        let note = note.into();
        if self.note != note {
            self.note = note;
            cx.notify();
        }
    }

    pub fn land_on(&mut self, at: usize, cx: &mut Context<Self>) {
        self.at = at.min(self.count.saturating_sub(1));
        self.land = Some(self.at);
        cx.notify();
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn at(&self) -> usize {
        self.at
    }

    pub fn height(&self, space: Space) -> f32 {
        if self.nothing() { 0. } else { HEAD + UNDER_HEAD + self.cards_height(space) }
    }

    fn cards_height(&self, space: Space) -> f32 {
        (self.tall)(self.cards.width(space)) + 2. * AROUND
    }

    fn nothing(&self) -> bool {
        self.count == 0 && matches!(self.state, State::Full)
    }

    fn step_px(&self, window: &Window) -> f32 {
        self.step * f32::from(window.rem_size()) / 16.
    }

    fn seen(&self, window: &Window) -> f32 {
        -f32::from(self.scroll.offset().x) / self.step_px(window)
    }

    fn page(&mut self, ahead: bool, window: &mut Window, cx: &mut Context<Self>) {
        let whole = self.cards.whole(Space::of(window));
        let to = turned(self.seen(window), whole, ahead);
        self.glide.go(-to * self.step_px(window), cx.entity_id(), window, cx);
    }

    fn go(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.at = to.min(self.count.saturating_sub(1));
        let whole = self.cards.whole(Space::of(window));
        if let Some(first) = brought_in(self.at, self.seen(window), whole) {
            self.glide.go(-first * self.step_px(window), cx.entity_id(), window, cx);
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if self.count == 0 || !matches!(self.state, State::Full) {
            return;
        }
        let plain = !press.modifiers.modified();
        match press.key.as_str() {
            "left" if plain => self.go(self.at.saturating_sub(1), window, cx),
            "right" if plain => self.go(self.at + 1, window, cx),
            "home" if plain => self.go(0, window, cx),
            "end" if plain => self.go(self.count, window, cx),
            _ if self.keys.clone().is_some_and(|keys| keys(self.at, press, window, cx)) => {}
            "enter" if plain => cx.emit(Pressed::Open(self.at)),
            key if key.chars().count() == 1 && !press.modifiers.control && !press.modifiers.alt => {
                let named = if press.modifiers.shift { format!("shift-{key}") } else { key.to_string() };
                cx.emit(Pressed::Key(self.at, named.into()));
                return;
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn settle(&mut self, space: Space, window: &Window) {
        self.step = self.cards.width(space) + GAP;
        let step = self.step_px(window);
        let resized = self.drawn > 0. && (self.drawn - step).abs() > 0.01;
        let kept = resized.then(|| -f32::from(self.scroll.offset().x) / self.drawn);
        self.drawn = step;
        if let Some(first) = self.land.take().map(|at| at as f32).or(kept) {
            let first = first.min(furthest(self.count, self.step, space));
            self.scroll.set_offset(point(px(-first * step), px(0.)));
        }
    }

    fn title(&self, look: &Look) -> AnyElement {
        let words = div().section_words().text_color(look.text).whitespace_nowrap().child(self.name.clone());
        let title = div().id("title").flex().flex_none().h_full().items_center().gap(u(4.)).child(words);
        let Some(open) = self.heading.clone() else {
            return title.role(Role::Heading).aria_label(self.name.clone()).test_support().into_any_element();
        };
        let ring = ring(look);
        title
            .role(Role::Link)
            .aria_label(self.name.clone())
            .tab_index(0)
            .rounded(u(8.))
            .cursor_pointer()
            .focus_visible(move |title| title.shadow(ring))
            .on_click(move |_, window, cx| open(window, cx))
            .child(icon("chevron-right").size(u(18.)).text_color(look.muted))
            .test_support()
            .into_any_element()
    }

    fn tools(&self, space: Space, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let full = matches!(self.state, State::Full);
        let seen = self.seen(window);
        let (before, after) = (full && seen > 0.01, full && seen < furthest(self.count, self.step, space) - 0.01);
        let arrow = |id, sign, name, there: bool| icon_button(id, sign, name).off((!there).then(SharedString::default));
        let name = self.name.clone();
        let more = self.menu.clone().map(|menu| {
            icon_button("row-more", "ellipsis", format!("More for {name}")).on_click(
                move |event: &ClickEvent, window, cx| {
                    let items = menu(window, cx);
                    layers::menu(name.clone(), items, At::Point(event.position()), window, cx);
                },
            )
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .mr(u(-12.))
            .children(self.extra.as_ref().map(|button| button()))
            .children(more)
            .when(!on_phone(), |tools| {
                tools
                    .child(
                        arrow("earlier", "chevron-left", "Earlier in this row", before)
                            .on_click(cx.listener(|shelf, _, window, cx| shelf.page(false, window, cx))),
                    )
                    .child(
                        arrow("later", "chevron-right", "Later in this row", after)
                            .on_click(cx.listener(|shelf, _, window, cx| shelf.page(true, window, cx))),
                    )
            })
    }

    fn row(&self, space: Space, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.cards.width(space);
        let first = (self.seen(window).max(0.).floor() as usize).saturating_sub(AHEAD).min(self.count);
        let last = (first + self.cards.whole(space) + 2 * AHEAD + 2).min(self.count);
        let focused = self.focus.is_focused(window);
        let draw = self.draw.clone();
        let cards: Vec<AnyElement> =
            (first..last).map(|at| draw(at, width, focused && at == self.at, window, cx)).collect();
        let whole = (self.step * self.count as f32 - GAP).max(0.);
        div()
            .id("cards")
            .role(Role::List)
            .aria_label(self.name.clone())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|shelf, event, window, cx| shelf.key(event, window, cx)))
            .relative()
            .h(u(self.cards_height(space)))
            .child(
                div()
                    .id("moving")
                    .size_full()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .py(u(AROUND))
                    .child(
                        div()
                            .w(u(whole + space.left() + space.class.side()))
                            .pl(u(space.left() + first as f32 * self.step))
                            .flex()
                            .items_start()
                            .gap(u(GAP))
                            .children(cards),
                    ),
            )
            .child(self.glide.wheel())
            .test_support()
            .into_any_element()
    }

    fn body(&self, space: Space, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let place = div().pl(u(space.left())).pr(u(space.class.side())).h(u(self.cards_height(space)));
        match self.state.clone() {
            State::Full => self.row(space, window, cx),
            State::Waiting => {
                let (width, count) = (self.cards.width(space), self.cards.whole(space) + 1);
                let grey = skeleton("grey");
                let upright = (self.tall)(width) > width;
                let grey = if upright { grey.covers(width, count) } else { grey.wide(width, count) };
                place.pr_0().py(u(AROUND)).overflow_hidden().child(grey.one_line()).into_any_element()
            }
            State::Failed(again) => {
                let look = look::of(cx);
                let block = div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(u(12.))
                    .rounded(u(12.))
                    .border_1()
                    .border_color(look.line)
                    .body_words()
                    .text_color(look.body)
                    .child("Couldn't load this.")
                    .child(
                        button("again", "Try again").icon("rotate-cw").on_click(move |_, window, cx| again(window, cx)),
                    );
                place.child(block).into_any_element()
            }
        }
    }
}

fn furthest(count: usize, step: f32, space: Space) -> f32 {
    ((step * count as f32 - GAP - space.content) / step).max(0.)
}

fn turned(seen: f32, whole: usize, ahead: bool) -> f32 {
    let (first, whole) = (seen.round(), whole.max(1) as f32);
    if ahead { first + whole } else { (first - whole).max(0.) }
}

fn brought_in(at: usize, seen: f32, whole: usize) -> Option<f32> {
    let (at, whole) = (at as f32, whole.max(1) as f32);
    if at < seen { Some(at) } else { (at > seen + whole - 1.).then_some(at - whole + 1.) }
}

pub fn heading(name: impl Into<SharedString>, note: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let look = look::of(cx);
    let name = div().section_words().text_color(look.text).child(name.into());
    noted(div().h(u(HEAD)).flex().items_center().gap(u(12.)).child(name), note.into(), look)
}

fn noted(head: gpui::Div, note: SharedString, look: &Look) -> gpui::Div {
    head.when(!note.is_empty(), |head| {
        head.child(div().min_w_0().pt(u(4.)).small_words().text_color(look.muted).truncate().child(note))
    })
}

impl Render for Shelf {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.nothing() {
            return div().into_any_element();
        }
        let look = look::of(cx).clone();
        let space = Space::of(window);
        self.settle(space, window);
        let head = div().flex().flex_1().min_w_0().h_full().items_center().gap(u(12.)).child(self.title(&look));
        let head = div()
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .h(u(HEAD))
            .flex()
            .items_center()
            .justify_between()
            .gap(u(16.))
            .child(noted(head, self.note.clone(), &look))
            .child(self.tools(space, window, cx));
        let body = self.body(space, window, cx);
        div()
            .id("shelf")
            .role(Role::Region)
            .aria_label(self.name.clone())
            .w_full()
            .flex()
            .flex_col()
            .gap(u(UNDER_HEAD))
            .child(head)
            .child(body)
            .into_any_element()
    }
}

pub fn seen_width(space: Space, scale: Pixels) -> Pixels {
    scale * space.page / 16.
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui::{Entity, MouseButton, ScrollDelta, TestAppContext, WindowHandle, size};
    use gpui_kit::component::Root;
    use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};

    use super::*;
    use crate::parts::rail;

    type Drawn = Rc<RefCell<Vec<usize>>>;

    fn made(
        cx: &mut TestAppContext,
        card: impl Fn(usize, f32) -> AnyElement + 'static,
    ) -> (WindowHandle<Root>, Entity<Shelf>) {
        cx.update(gpui_kit::init);
        cx.update(|cx| look::apply(look::Taste::default(), cx));
        let kept: Rc<RefCell<Option<Entity<Shelf>>>> = Rc::default();
        let made = kept.clone();
        let window = cx.open_window(size(px(1360.), px(860.)), move |window, cx| {
            let draw = move |at: usize, width: f32, _: bool, _: &mut Window, _: &mut App| card(at, width);
            let shelf = cx.new(|cx| Shelf::new("Up next", Cards::Wide, draw, cx));
            *made.borrow_mut() = Some(shelf.clone());
            Root::new(shelf, window, cx)
        });
        let shelf = kept.borrow().clone().unwrap();
        (window, shelf)
    }

    fn room(cx: &mut TestAppContext) -> (WindowHandle<Root>, Entity<Shelf>, Drawn) {
        let drawn = Drawn::default();
        let seen = drawn.clone();
        let (window, shelf) = made(cx, move |at, width| {
            seen.borrow_mut().push(at);
            div().w(u(width)).h(u(100.)).flex_none().into_any_element()
        });
        (window, shelf, drawn)
    }

    #[gpui_kit::test]
    fn only_the_cards_near_the_window_are_drawn(cx: &mut TestAppContext) {
        let (window, shelf, drawn) = room(cx);
        cx.update_window(window.into(), |_, window, cx| {
            shelf.update(cx, |shelf, cx| shelf.fill(500, cx));
            window.render_frame(cx);
            assert_eq!(drawn.borrow().iter().max(), Some(&13));
            shelf.update(cx, |shelf, cx| shelf.land_on(200, cx));
            drawn.borrow_mut().clear();
            window.render_frame(cx);
            assert_eq!(drawn.borrow().iter().min(), Some(&196));
            assert!(drawn.borrow().iter().max() <= Some(&210));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_wheel_a_swipe_and_a_drag_move_the_row(cx: &mut TestAppContext) {
        let (window, shelf, _) = room(cx);
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window.into(), |_, window, cx| {
            shelf.update(cx, |shelf, cx| shelf.fill(50, cx));
            window.render_frame(cx);
            let seen = |cx: &App| -f32::from(shelf.read(cx).scroll.offset().x);
            window.scroll("cards", ScrollDelta::Lines(point(-3., 0.)), cx);
            let notch = seen(cx);
            assert!(notch >= 120., "{notch}");
            window.render_frame(cx);
            window.scroll("cards", ScrollDelta::Pixels(point(px(-50.), px(0.))), cx);
            assert_eq!(seen(cx), notch + 50.);
            window.render_frame(cx);
            window.scroll("cards", ScrollDelta::Lines(point(0., -3.)), cx);
            assert_eq!(seen(cx), notch + 50.);

            let hand = |x: f32| point(px(x), px(100.));
            let left = MouseButton::Left;
            window.pointer_move(hand(900.), None, cx);
            window.pointer_down(hand(900.), left, cx);
            window.pointer_move(hand(897.), Some(left), cx);
            assert_eq!(seen(cx), notch + 50.);
            window.pointer_move(hand(700.), Some(left), cx);
            window.render_frame(cx);
            assert_eq!(seen(cx), notch + 250.);
            window.pointer_move(hand(1000.), Some(left), cx);
            assert_eq!(seen(cx), (notch - 50.).max(0.));
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn a_dragged_card_does_not_open(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        let (window, shelf) = made(cx, move |at, width| {
            let count = count.clone();
            let card = div().id(("card", at)).w(u(width)).h(u(100.)).flex_none();
            card.on_click(move |_, _, _| count.set(count.get() + 1)).into_any_element()
        });
        cx.update(|cx| cx.set_reduce_motion(true));
        cx.update_window(window.into(), |_, window, cx| {
            shelf.update(cx, |shelf, cx| shelf.fill(50, cx));
            window.render_frame(cx);
            let left = MouseButton::Left;
            let hand = |x: f32| point(px(x), px(100.));
            for (from, to, clicked) in [(500., 380., 0), (500., 500., 1), (500., 620., 1), (300., 302., 2)] {
                window.pointer_move(hand(from), None, cx);
                window.pointer_down(hand(from), left, cx);
                window.pointer_move(hand(to), Some(left), cx);
                window.pointer_up(hand(to), left, cx);
                window.render_frame(cx);
                assert_eq!(clicks.get(), clicked, "{from} to {to}");
            }
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn the_arrow_keys_stay_inside_the_row(cx: &mut TestAppContext) {
        let (window, shelf, _) = room(cx);
        let opened = Rc::new(Cell::new(None));
        let told = opened.clone();
        let _heard = cx.update(|cx| {
            cx.subscribe(&shelf, move |_, pressed: &Pressed, _| {
                if let Pressed::Open(at) = pressed {
                    told.set(Some(*at));
                }
            })
        });
        cx.update_window(window.into(), |_, window, cx| {
            shelf.update(cx, |shelf, cx| shelf.fill(3, cx));
            window.render_frame(cx);
            let focus = shelf.focus_handle(cx);
            focus.focus(window, cx);
            window.render_frame(cx);
            for (key, at) in [("left", 0), ("right", 1), ("end", 2), ("right", 2), ("enter", 2), ("home", 0)] {
                window.press(key, cx);
                assert_eq!(shelf.read(cx).at(), at, "{key}");
            }
        })
        .unwrap();
        cx.run_until_parked();
        assert_eq!(opened.get(), Some(2));
    }

    #[gpui_kit::test]
    fn an_empty_row_takes_no_room_and_a_failed_one_all_of_it(cx: &mut TestAppContext) {
        let (_, shelf, _) = room(cx);
        let space = Space::new(1360., 860.);
        shelf.update(cx, |shelf, cx| {
            let waiting = shelf.height(space);
            shelf.fail(|_, _| {}, cx);
            assert_eq!(shelf.height(space), waiting);
            shelf.fill(1, cx);
            assert_eq!(shelf.height(space), waiting);
            shelf.fill(0, cx);
            assert_eq!(shelf.height(space), 0.);
        });
    }

    #[test]
    fn a_row_always_shows_half_a_card_more() {
        for (window, cards, whole, width) in [
            (360. + rail(), Cards::Wide, 1, 202.7),
            (360. + rail(), Cards::Covers, 2, 115.2),
            (393. + rail(), Cards::Covers, 2, 128.4),
            (900., Cards::Wide, 3, 206.9),
            (1360., Cards::Wide, 4, 252.4),
            (1707., Cards::Wide, 5, 266.7),
            (2560., Cards::Wide, 7, 298.7),
            (900., Cards::Covers, 4, 157.3),
            (1360., Cards::Covers, 6, 169.8),
            (1707., Cards::Covers, 8, 166.9),
            (2560., Cards::Covers, 11, 189.2),
        ] {
            let space = Space::new(window, 860.);
            assert_eq!(cards.whole(space), whole, "{window}");
            assert!((cards.width(space) - width).abs() < 1., "{window}: {}", cards.width(space));
        }
    }

    #[test]
    fn the_arrows_turn_whole_cards_and_stop_at_the_start() {
        assert_eq!(turned(0., 4, true), 4.);
        assert_eq!(turned(3.5, 4, false), 0.);
        assert_eq!(turned(9.5, 4, false), 6.);
        assert_eq!(turned(2.1, 0, true), 3.);
    }

    #[test]
    fn a_card_that_is_seen_moves_nothing() {
        assert_eq!(brought_in(2, 0., 4), None);
        assert_eq!(brought_in(4, 0., 4), Some(1.));
        assert_eq!(brought_in(1, 2.5, 4), Some(1.));
        assert_eq!(brought_in(3, 2.5, 4), None);
    }

    #[test]
    fn a_row_that_fits_cannot_be_moved() {
        let space = Space::new(1360., 860.);
        let step = Cards::Wide.width(space) + GAP;
        assert_eq!(furthest(4, step, space), 0.);
        assert!((furthest(20, step, space) - 15.5).abs() < 0.05);
        assert_eq!(furthest(0, step, space), 0.);
    }
}
