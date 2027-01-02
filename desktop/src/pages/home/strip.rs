use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, ClickEvent, Context, FocusHandle, Focusable, KeyDownEvent, Role, ScrollHandle, SharedString,
    WeakEntity, Window, div, px,
};
use gpui_kit::TestSupportExt as _;

use super::Home;
use super::faces::{self, Face, no_list_words};
use crate::look::{self, Words, u};
use crate::parts::button::{Button, button, icon_button};
use crate::parts::controls::{segments, skeleton};
use crate::parts::glide::Glide;
use crate::parts::layers::{self, At};
use crate::parts::menu::Item;
use crate::parts::shelf::Cards;
use crate::parts::{Space, icon, on_phone, ring};
use crate::rules::home::{Period, Row};

const GAP: f32 = 16.;
const HEAD: f32 = 44.;
const AROUND: f32 = 4.;
const AHEAD: usize = 2;
const LINE: f32 = 44.;
const START: (f32, f32) = (320., 96.);
const FAILED: f32 = 112.;
const ALERT: f32 = 48.;
const LEAD: f32 = 0.52;
const PERIODS_FROM: f32 = 560.;
const LINE_UP: &str = "Line up episodes to play one after another";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Body {
    #[default]
    Nothing,
    Folded,
    Grey,
    Failed,
    NoneToday,
    CaughtUp(SharedString, Option<i64>),
    Start(bool),
    Cards(Rc<Vec<Face>>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub note: SharedString,
    pub body: Body,
    pub period: Period,
    pub old: bool,
    pub empty_list: bool,
    pub alerts_off: bool,
    pub first: bool,
    pub last: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Size {
    pub card: f32,
    pub lead: f32,
    pub step: f32,
    pub whole: usize,
    pub cards: f32,
}

pub fn wide(row: Row) -> bool {
    matches!(row, Row::UpNext | Row::Released | Row::Airing)
}

pub fn size(row: Row, view: &View, space: Space) -> Size {
    let kind = if wide(row) { Cards::Wide } else { Cards::Covers };
    let stated = matches!(&view.body, Body::Cards(faces) if faces.iter().any(|face| face.state.is_some()));
    let (whole, card, lead) = if row == Row::TopTen {
        let whole = match kind.whole(space) {
            2 => 1,
            whole => (whole * 2).div_ceil(3).max(2),
        };
        let step = (space.content - GAP * whole as f32) / (whole as f32 + 0.5);
        let card = step / (1. + LEAD);
        (whole, card, step - card)
    } else {
        (kind.whole(space), kind.width(space), 0.)
    };
    let under = if row == Row::Upcoming && !view.alerts_off { ALERT } else { 0. };
    let cards = faces::height(!wide(row), stated, card) + under + 2. * AROUND;
    Size { card, lead, step: card + lead + GAP, whole, cards }
}

fn starts(connected: bool, space: Space) -> (usize, f32) {
    let count = 3 - usize::from(connected) - usize::from(on_phone());
    let across = if space.columns(START.0, GAP) >= count { count } else { 1 };
    (count / across, space.column(across, GAP))
}

pub fn tall(row: Row, view: &View, space: Space) -> f32 {
    match &view.body {
        Body::Nothing => 0.,
        Body::Folded => HEAD,
        Body::NoneToday => HEAD + LINE,
        Body::CaughtUp(..) if space.narrow() => 2. * LINE,
        Body::CaughtUp(..) => LINE,
        Body::Start(connected) => {
            let lines = starts(*connected, space).0 as f32;
            HEAD + lines * START.1 + (lines - 1.) * GAP
        }
        Body::Failed => HEAD + failed(row, size(row, view, space)),
        Body::Grey | Body::Cards(_) => HEAD + size(row, view, space).cards,
    }
}

fn failed(row: Row, size: Size) -> f32 {
    let quiet = matches!(row, Row::UpNext | Row::ForYou | Row::Sequels);
    if quiet { FAILED } else { size.cards }
}

#[derive(Clone)]
pub struct Dragged(pub Row);

pub struct Ghost(pub SharedString);

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        div()
            .h(u(44.))
            .px(u(16.))
            .flex()
            .items_center()
            .gap(u(8.))
            .rounded(u(10.))
            .bg(look.float)
            .border_1()
            .border_color(look.accent)
            .shadow(look.lifted())
            .strong_words()
            .text_color(look.text)
            .child(icon("grip-vertical").size(u(18.)).text_color(look.muted))
            .child(self.0.clone())
    }
}

pub struct Strip {
    pub row: Row,
    view: View,
    home: WeakEntity<Home>,
    at: usize,
    scroll: ScrollHandle,
    glide: Glide,
    focus: FocusHandle,
    whole: FocusHandle,
    step: f32,
    land: Option<usize>,
}

impl Focusable for Strip {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Strip {
    pub fn new(row: Row, home: WeakEntity<Home>, cx: &mut Context<Self>) -> Self {
        let scroll = ScrollHandle::new();
        Self {
            row,
            view: View::default(),
            home,
            at: 0,
            glide: Glide::new(scroll.clone(), Axis::Horizontal),
            scroll,
            focus: cx.focus_handle().tab_stop(true),
            whole: cx.focus_handle(),
            step: 1.,
            land: None,
        }
    }

    pub fn whole(&self) -> &FocusHandle {
        &self.whole
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn takes_focus(&self) -> bool {
        matches!(self.view.body, Body::Cards(_))
    }

    pub fn fill(&mut self, view: View, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        if self.view.period != view.period {
            self.start_over();
        }
        self.view = view;
        self.at = self.at.min(self.count().saturating_sub(1));
        cx.notify();
    }

    pub fn land_on(&mut self, at: usize, cx: &mut Context<Self>) {
        self.land = Some(at);
        self.at = at;
        cx.notify();
    }

    fn start_over(&mut self) {
        self.at = 0;
        self.land = Some(0);
    }

    fn faces(&self) -> &[Face] {
        match &self.view.body {
            Body::Cards(faces) => faces,
            _ => &[],
        }
    }

    fn count(&self) -> usize {
        self.faces().len()
    }

    fn step_px(&self, window: &Window) -> f32 {
        self.step * f32::from(window.rem_size()) / 16.
    }

    fn seen(&self, window: &Window) -> f32 {
        -f32::from(self.scroll.offset().x) / self.step_px(window)
    }

    fn whole_cards(&self, window: &Window) -> usize {
        size(self.row, &self.view, Space::of(window)).whole.max(1)
    }

    fn page(&mut self, ahead: bool, window: &mut Window, cx: &mut Context<Self>) {
        let whole = self.whole_cards(window) as f32;
        let first = self.seen(window).round();
        let to = if ahead { first + whole } else { first - whole };
        self.glide.go(-(to.max(0.) * self.step_px(window)), cx.entity_id(), window, cx);
    }

    fn go(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let to = to.min(self.count().saturating_sub(1));
        self.at = to;
        let (seen, whole, place) = (self.seen(window), self.whole_cards(window) as f32, to as f32);
        let step = self.step_px(window);
        if place < seen {
            self.glide.go(-place * step, cx.entity_id(), window, cx);
        } else if place > seen + whole - 1. {
            self.glide.go(-(place - whole + 1.) * step, cx.entity_id(), window, cx);
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        let Some(face) = self.faces().get(self.at).cloned() else { return };
        let plain = !press.modifiers.modified();
        match press.key.as_str() {
            "left" if plain => self.go(self.at.saturating_sub(1), window, cx),
            "right" if plain => self.go(self.at + 1, window, cx),
            "home" if plain => self.go(0, window, cx),
            "end" if plain => self.go(self.count(), window, cx),
            _ if face.key(press, window, cx) => return cx.stop_propagation(),
            _ => return,
        }
        let row = self.row;
        let bring = self.tell(move |home, window, cx| home.bring(row, window, cx));
        window.defer(cx, move |window, cx| bring(window, cx));
        cx.stop_propagation();
    }

    fn title(&self) -> SharedString {
        if matches!(self.view.body, Body::Start(_)) { "Start here".into() } else { self.row.title().into() }
    }

    fn tell(&self, act: impl Fn(&mut Home, &mut Window, &mut Context<Home>) + 'static) -> Tell {
        let home = self.home.clone();
        Rc::new(move |window, cx| {
            let _ = home.update(cx, |home, cx| act(home, window, cx));
        })
    }

    fn periods(&self) -> Vec<Item> {
        let turn = |period: Period| self.tell(move |home, _, cx| home.turn(period, cx));
        let mut items: Vec<Item> = Period::ALL
            .into_iter()
            .map(|period| {
                let act = turn(period);
                Item::run(period.label(), move |window, cx| act(window, cx)).ticked(self.view.period == period)
            })
            .collect();
        items.push(Item::line());
        items
    }

    fn menu(&self) -> Vec<Item> {
        let row = self.row;
        let folded = self.view.body == Body::Folded;
        let run = |words: &'static str, act: Tell| Item::run(words, move |window, cx| act(window, cx));
        let end = |there: bool, why: &'static str| there.then(|| SharedString::from(why));
        vec![
            run("Move up", self.tell(move |home, _, cx| home.shift(row, -1, cx)))
                .icon("arrow-up")
                .off(end(self.view.first, "This is the first row")),
            run("Move down", self.tell(move |home, _, cx| home.shift(row, 1, cx)))
                .icon("arrow-down")
                .off(end(self.view.last, "This is the last row")),
            run(if folded { "Unfold" } else { "Fold" }, self.tell(move |home, _, cx| home.fold(row, !folded, cx)))
                .icon(if folded { "chevron-down" } else { "chevron-up" }),
            run("Hide this row", self.tell(move |home, _, cx| home.hide(row, cx))).icon("eye-off"),
            Item::line(),
            run("Edit Home", self.tell(|home, window, cx| home.edit_home(window, cx))).icon("sliders-horizontal"),
        ]
    }

    fn own_button(&self) -> Option<Button> {
        match self.row {
            Row::UpNext => {
                let words = if self.view.empty_list { "Line up episodes" } else { "Edit list" };
                let open = self.tell(|home, window, cx| home.edit_list(window, cx));
                let edit = if on_phone() {
                    icon_button("edit-list", "list-video", words)
                } else {
                    button("edit-list", words).plain().icon("list-video")
                };
                let edit = if self.view.empty_list { edit.tip(LINE_UP) } else { edit };
                Some(edit.on_click(move |_, window, cx| open(window, cx)))
            }
            Row::Upcoming if self.view.alerts_off => {
                let open = self.tell(|home, window, cx| home.open_alerts(window, cx));
                Some(button("alerts-on", "Turn alerts on").on_click(move |_, window, cx| open(window, cx)))
            }
            _ => None,
        }
    }

    fn head(&self, space: Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let row = self.row;
        let title = self.title();
        let start = matches!(self.view.body, Body::Start(_));
        let opens = self.home.upgrade().is_some_and(|home| home.read(cx).opens(row, cx));
        let open = self.tell(move |home, window, cx| home.open_row(row, window, cx));
        let period = (row == Row::TopTen && self.view.body != Body::Folded && space.content < PERIODS_FROM)
            .then(|| SharedString::from(self.view.period.label()));
        let note = period.unwrap_or_else(|| self.view.note.clone());
        let ghost = title.clone();
        let name = div()
            .id("title")
            .flex()
            .flex_none()
            .h_full()
            .items_center()
            .gap(u(4.))
            .rounded(u(8.))
            .child(div().section_words().text_color(look.text).child(title.clone()))
            .when(opens, |it| {
                it.role(Role::Link)
                    .aria_label(title.clone())
                    .tab_index(0)
                    .cursor_pointer()
                    .focus_visible({
                        let ring = ring(&look);
                        move |it| it.shadow(ring)
                    })
                    .on_click(move |_, window, cx| open(window, cx))
                    .child(icon("chevron-right").size(u(18.)).text_color(look.muted))
            })
            .when(!start, |it| it.on_drag(Dragged(row), move |_, _, _, cx| cx.new(|_| Ghost(ghost.clone()))))
            .test_support();
        div()
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .h(u(HEAD))
            .flex()
            .items_center()
            .justify_between()
            .gap(u(16.))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(u(12.))
                    .child(name)
                    .children(self.chooser(space))
                    .when(!note.is_empty(), |it| {
                        let words = div().min_w_0().pt(u(4.)).small_words().text_color(look.muted).truncate();
                        it.child(words.child(note))
                    }),
            )
            .when(!start, |it| it.child(self.tools(cx)))
    }

    fn chooser(&self, space: Space) -> Option<impl IntoElement + use<>> {
        let there = self.row == Row::TopTen && self.view.body != Body::Folded && space.content >= PERIODS_FROM;
        let turn = self.home.clone();
        let periods = segments("period", "Top 10 period", self.view.period).light().on_change(move |period, _, cx| {
            let _ = turn.update(cx, |home, cx| home.turn(period, cx));
        });
        there.then(|| Period::ALL.into_iter().fold(periods, |all, period| all.part(period, period.label())))
    }

    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let row = self.row;
        let folded = self.view.body == Body::Folded;
        let (offset, most) = (self.scroll.offset().x, self.scroll.max_offset().x);
        let (before, after) = (offset < px(-1.), -offset < most - px(1.));
        let moves = matches!(self.view.body, Body::Cards(_));
        let arrow = |id, sign, name, there: bool| {
            icon_button(id, sign, name).off((!there || !moves).then(SharedString::default))
        };
        let unfold = self.tell(move |home, _, cx| home.fold(row, false, cx));
        div()
            .flex()
            .flex_none()
            .items_center()
            .mr(u(-12.))
            .children(self.own_button().filter(|_| !folded))
            .when(folded, |it| {
                it.child(
                    button("show-row", "Show")
                        .icon("chevron-down")
                        .name(format!("Show {}", row.title()))
                        .on_click(move |_, window, cx| unfold(window, cx)),
                )
            })
            .child(self.more(cx))
            .when(!folded && !on_phone(), |it| {
                it.child(
                    arrow("earlier", "chevron-left", "Earlier in this row", before)
                        .on_click(cx.listener(|strip, _, window, cx| strip.page(false, window, cx))),
                )
                .child(
                    arrow("later", "chevron-right", "Later in this row", after)
                        .on_click(cx.listener(|strip, _, window, cx| strip.page(true, window, cx))),
                )
            })
    }

    fn more(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = self.row.title();
        let name = format!("More for {title}");
        icon_button("row-more", "ellipsis", name).on_click(cx.listener(move |strip, event: &ClickEvent, window, cx| {
            let slim = Space::of(window).content < PERIODS_FROM;
            let hidden = strip.row == Row::TopTen && slim && strip.view.body != Body::Folded;
            let mut items = if hidden { strip.periods() } else { Vec::new() };
            items.extend(strip.menu());
            layers::menu(title, items, At::Point(event.position()), window, cx);
        }))
    }

    fn body(&mut self, space: Space, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let size = size(self.row, &self.view, space);
        let inset = |it: gpui::Div| it.pl(u(space.left())).pr(u(space.class.side()));
        let look = look::of(cx).clone();
        Some(match self.view.body.clone() {
            Body::Nothing | Body::Folded | Body::CaughtUp(..) => return None,
            Body::Cards(faces) => self.cards(&faces, size, space, window, cx),
            Body::Grey => {
                let grey = skeleton("grey");
                let count = size.whole + 1;
                let grey = if wide(self.row) { grey.wide(size.card, count) } else { grey.covers(size.card, count) };
                inset(div()).h(u(size.cards)).py(u(AROUND)).overflow_hidden().child(grey).into_any_element()
            }
            Body::Failed => {
                let row = self.row;
                let again = self.tell(move |home, _, cx| home.again(row, cx));
                inset(div())
                    .h(u(failed(row, size)))
                    .child(
                        div()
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
                            .child(no_list_words(self.view.period))
                            .child(button("again", "Try again").icon("rotate-cw").on_click(move |_, window, cx| {
                                again(window, cx);
                            })),
                    )
                    .into_any_element()
            }
            Body::NoneToday => {
                let open = self.tell(move |home, window, cx| home.open_row(Row::Airing, window, cx));
                inset(div())
                    .h(u(LINE))
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .body_words()
                    .text_color(look.muted)
                    .child("Nothing airs today.")
                    .child(button("week", "See the full week").plain().on_click(move |_, window, cx| open(window, cx)))
                    .into_any_element()
            }
            Body::Start(connected) => inset(div()).child(self.start_here(connected, space, cx)).into_any_element(),
        })
    }

    fn cards(
        &mut self,
        faces: &Rc<Vec<Face>>,
        size: Size,
        space: Space,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.step = size.step;
        let step = self.step_px(window);
        if let Some(land) = self.land.take() {
            let most = (size.step * faces.len() as f32 - GAP - space.content).max(0.) * step / size.step;
            self.scroll.set_offset(gpui::point(px(-(land as f32 * step).min(most)), px(0.)));
        }
        let first = (self.seen(window).max(0.).floor() as usize).saturating_sub(AHEAD);
        let last = (first + size.whole + 2 * AHEAD + 2).min(faces.len());
        let first = first.min(last);
        let focused = self.focus.is_focused(window);
        let cards: Vec<AnyElement> = (first..last)
            .map(|at| {
                let card = faces::draw(&faces[at], size.card, size.lead, focused && at == self.at, cx);
                if self.row != Row::Upcoming || self.view.alerts_off {
                    return card;
                }
                let alert = faces[at].alert(cx);
                let id = SharedString::from(format!("coming-{}", faces[at].id()));
                div().id(id).flex_none().w(u(size.card)).child(card).children(alert).into_any_element()
            })
            .collect();
        let whole = size.step * faces.len() as f32 - GAP;
        div()
            .id("cards")
            .role(Role::List)
            .aria_label(self.row.title())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|strip, event, window, cx| strip.key(event, window, cx)))
            .relative()
            .h(u(size.cards))
            .when(self.view.old, |it| it.opacity(0.5))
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
                            .pl(u(space.left() + first as f32 * size.step))
                            .flex()
                            .items_start()
                            .gap(u(GAP))
                            .children(cards),
                    ),
            )
            .child(self.glide.wheel())
            .child(self.glide.bar(space.left(), space.class.side()))
            .test_support()
            .into_any_element()
    }

    fn caught_up(
        &self,
        words: SharedString,
        show: Option<i64>,
        space: Space,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let edit = self.tell(|home, window, cx| home.edit_list(window, cx));
        let narrow = space.narrow();
        let told = div().min_w_0().strong_words().text_color(look.text);
        let told = if narrow { told.line_clamp(2).text_ellipsis() } else { told.truncate() };
        let line = || div().h(u(LINE)).flex().items_center().gap(u(12.));
        let said =
            line().min_w_0().child(icon("circle-check").size(u(20.)).text_color(look.good)).child(told.child(words));
        let go = show.map(|show| {
            button("next-show", "Go to show").plain().on_click(move |event, window, cx| {
                crate::nav::open_as(crate::state::places::Place::Show(show), crate::nav::how(event, cx), window, cx);
            })
        });
        let edit = button("edit-list", "Line up episodes")
            .plain()
            .icon("list-video")
            .tip(LINE_UP)
            .on_click(move |_, window, cx| edit(window, cx));
        div()
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .flex()
            .when(narrow, |all| all.flex_col())
            .when(!narrow, |all| all.gap(u(12.)))
            .child(said)
            .child(line().flex_none().children(go).child(edit))
    }

    fn start_here(&self, connected: bool, space: Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let (lines, width) = starts(connected, space);
        let ways = [
            ("connect", "user", "Connect AniList", "Brings your list and your progress here.", Way::Account),
            ("folder", "folder-open", "Add a folder of anime you have", "Plays straight from disk.", Way::Folder),
            ("popular", "flame", "See what's popular", "Pick a show and press Play.", Way::Popular),
        ];
        let ways = ways.into_iter().filter(|(.., way)| match way {
            Way::Account => !connected,
            Way::Folder => !on_phone(),
            Way::Popular => true,
        });
        let cards: Vec<_> = ways
            .map(|(id, sign, title, line, way)| {
                let go = self.tell(move |home, window, cx| home.start(way, window, cx));
                let ring = ring(&look);
                let over = look.hover_row;
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(title)
                    .tab_index(0)
                    .flex_none()
                    .w(u(width))
                    .h(u(START.1))
                    .px(u(16.))
                    .flex()
                    .items_center()
                    .gap(u(16.))
                    .rounded(u(12.))
                    .bg(look.card)
                    .border_1()
                    .border_color(look.line)
                    .cursor_pointer()
                    .hover(move |it| it.bg(over))
                    .focus_visible(move |it| it.shadow(ring))
                    .on_click(move |_, window, cx| go(window, cx))
                    .child(icon(sign).size(u(24.)).text_color(look.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().strong_words().text_color(look.text).child(title))
                            .child(div().pt(u(2.)).small_words().text_color(look.muted).child(line)),
                    )
                    .test_support()
            })
            .collect();
        div().flex().when(lines > 1, |all| all.flex_col()).gap(u(GAP)).children(cards)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Account,
    Folder,
    Popular,
}

type Tell = Rc<dyn Fn(&mut Window, &mut App)>;

impl Render for Strip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let row = self.row;
        let tint = look::of(cx).tint;
        let drop = self.home.clone();
        let whole = div()
            .id(SharedString::from(format!("row-{}", row.id())))
            .role(Role::Region)
            .aria_label(row.title())
            .track_focus(&self.whole)
            .w_full()
            .h(u(tall(row, &self.view, space)));
        if let Body::CaughtUp(words, show) = self.view.body.clone() {
            return whole.child(self.caught_up(words, show, space, cx)).test_support().into_any_element();
        }
        if self.view.body == Body::Nothing {
            return whole.into_any_element();
        }
        let body = self.body(space, window, cx);
        whole
            .flex()
            .flex_col()
            .drag_over::<Dragged>(move |style, dragged, _, _| if dragged.0 == row { style } else { style.bg(tint) })
            .on_drop(move |dragged: &Dragged, _, cx| {
                let moved = dragged.0;
                let _ = drop.update(cx, |home, cx| home.drop_on(moved, row, cx));
            })
            .child(self.head(space, cx))
            .children(body)
            .test_support()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_ranked_covers_ends_with_half_a_card() {
        for width in [900., 1360., 1707., 2560.] {
            let space = Space::new(width, 900.);
            let size = size(Row::TopTen, &View::default(), space);
            let shown = space.content / size.step;
            assert!((shown - size.whole as f32 - 0.5).abs() < 0.05, "{width}: {shown}");
            assert!((120. ..230.).contains(&size.card), "{width}: {}", size.card);
        }
    }

    #[test]
    fn a_waiting_row_is_as_tall_as_a_full_one_and_a_failed_one_no_taller() {
        let space = Space::new(1360., 860.);
        for row in Row::ALL {
            let high = |body: Body| tall(row, &View { body, ..View::default() }, space);
            let full = high(Body::Cards(Rc::default()));
            assert_eq!(high(Body::Grey), full);
            assert!(high(Body::Failed) <= full);
            assert_eq!((high(Body::Folded), high(Body::Nothing)), (44., 0.));
        }
    }

    #[test]
    fn upcoming_is_lower_without_its_alert_buttons() {
        let space = Space::new(1360., 860.);
        let high = |alerts_off| tall(Row::Upcoming, &View { body: Body::Grey, alerts_off, ..View::default() }, space);
        assert_eq!(high(false) - high(true), ALERT);
    }

    #[test]
    fn the_ways_to_start_fill_the_width_or_go_under_each_other() {
        let high = |connected, width| {
            let view = View { body: Body::Start(connected), ..View::default() };
            tall(Row::UpNext, &view, Space::new(width, 900.)) - 44.
        };
        assert_eq!((high(false, 1360.), high(false, 900.)), (96., 320.));
        assert_eq!((high(true, 900.), high(true, 600.)), (96., 208.));
        for (connected, count) in [(false, 3), (true, 2)] {
            for width in [600., 900., 1360., 1707., 2560.] {
                let space = Space::new(width, 900.);
                let (lines, card) = starts(connected, space);
                let across = count / lines;
                let filled = card * across as f32 + GAP * (across - 1) as f32;
                assert!((filled - space.content).abs() < 0.1, "{width}: {filled}");
            }
        }
    }

    #[test]
    fn a_row_keeps_room_for_a_state_only_when_a_card_has_one() {
        use crate::parts::card::Tone;
        use crate::rules::schedule::Clock;
        use crate::server::schedule::Aired;

        let space = Space::new(1707., 1067.);
        let clock = Clock { now_millis: 1_800_000_000_000, zone: jiff::tz::TimeZone::UTC, hour24: true };
        let item = Aired { anime_id: 1, episode: 2, airing_at: 1_800_001_000, ..Aired::default() };
        let plain = Face::today(&item, false, &clock);
        let ready = Face { state: Some(("Ready to play".into(), Tone::Air)), ..plain.clone() };
        let high =
            |faces: Vec<Face>| tall(Row::Airing, &View { body: Body::Cards(Rc::new(faces)), ..View::default() }, space);
        assert_eq!(high(vec![plain.clone()]), high(Vec::new()));
        assert!(high(vec![plain.clone(), ready]) > high(vec![plain]));
    }
}
