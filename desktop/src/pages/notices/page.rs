use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Role, SharedString, Task, Window, div,
};
use gpui_kit::TestSupportExt as _;

use super::panel::beyond_badge;
use super::row::{self, Shown};
use super::send;
use super::side::{Side, beside};
use super::strip::{Back, Strip, Track, at, stacked, step};
use crate::actions::clock;
use crate::look::{self, Class, Look, Words, u};
use crate::nav::{self, Spot, Top};
use crate::pages::Page;
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{notice, skeleton};
use crate::parts::empty::{BROKEN, empty};
use crate::parts::glide::Glide;
use crate::parts::layers::At;
use crate::parts::moves::{Moves, Places};
use crate::parts::settle::slot;
use crate::parts::{BAR, Space, below};
use crate::rules::alerts::{self, MOST, NEWEST_ONLY, PAGE};
use crate::rules::schedule::Clock;
use crate::server::schedule::{Notes, Which};
use crate::state::fetching::OlderNotes;
use crate::state::places::{Place, Schedule, When};
use crate::state::store::{Look as Got, Watch, Why, watch};
use crate::state::tabs::Scroll;

const MINUTE: Duration = Duration::from_secs(60);
const HEADING: f32 = 40.;
const FOOT: f32 = 60.;
const TIGHT: f32 = 384.;
const REFRESH_FAILED: &str = "Couldn't refresh. You see what was loaded before.";
const OLDER_FAILED: &str = "Couldn't load older ones. Try again.";

enum Line {
    Heading(&'static str),
    Row(usize),
}

pub struct Notifications {
    spot: Spot,
    notes: Watch<OlderNotes>,
    earlier: Option<Watch<OlderNotes>>,
    missed: bool,
    side: Entity<Side>,
    rows: Vec<Shown>,
    lines: Vec<Line>,
    tops: Vec<f32>,
    moves: Moves,
    at: usize,
    track: Track,
    strip: Strip,
    back_to: Back,
    most: (i64, i64),
    focus: FocusHandle,
    list: FocusHandle,
    _minute: Task<()>,
}

impl Notifications {
    pub fn new(_: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let track = Track::new(cx.entity_id());
        let kept = spot.note("limit", cx).parse().unwrap_or(PAGE);
        let side = cx.new(|cx| Side::new(&track, window, cx));
        cx.observe(&side, |_, _, cx| cx.notify()).detach();
        let minute = cx.spawn(async move |page, cx| {
            loop {
                cx.background_executor().timer(MINUTE).await;
                if page.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        let back = spot.scroll(cx).offset;
        let page = Self {
            spot,
            notes: watch(OlderNotes(kept), cx),
            earlier: None,
            missed: false,
            side,
            rows: Vec::new(),
            lines: Vec::new(),
            tops: vec![0.],
            moves: Moves::default(),
            at: 0,
            strip: Strip::new(&track),
            track,
            back_to: Back::to(back),
            most: (0, 0),
            focus: cx.focus_handle(),
            list: cx.focus_handle().tab_stop(true),
            _minute: minute,
        };
        cx.on_focus(&page.list, window, |page, window, cx| {
            if window.last_input_was_keyboard() {
                page.show(window, cx);
            }
            cx.notify();
        })
        .detach();
        page
    }

    fn show(&self, window: &mut Window, cx: &mut Context<Self>) {
        let top = self.top_of(self.at);
        let above = if self.at == 0 { HEADING } else { 0. };
        let below = if self.at + 1 == self.rows.len() { FOOT } else { 0. };
        self.strip.show(top - above, top + row::HEIGHT + below, window, cx);
    }

    fn page_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        let last = self.rows.len().saturating_sub(1);
        if self.focus.is_focused(window) && step(press, 0, self.rows.len()).is_some() {
            self.at = if press.key == "end" { last } else { 0 };
            self.list.focus(window, cx);
            cx.stop_propagation();
        } else if self.track.scroll_key(press, window, cx) {
            cx.stop_propagation();
        }
    }

    fn older(&mut self, cx: &mut Context<Self>) {
        let now = self.notes.ask(cx).0;
        let limit = (now + PAGE).min(MOST);
        self.earlier = Some(watch(OlderNotes(now), cx));
        self.missed = false;
        self.spot.keep("limit", &limit.to_string(), cx);
        self.notes.turn(OlderNotes(limit), cx);
        cx.notify();
    }

    fn settle_older(&mut self, cx: &mut Context<Self>) {
        match self.notes.look(cx) {
            Got::Failed(_) | Got::Away => {
                let Some(earlier) = self.earlier.take() else { return };
                let (spot, limit) = (self.spot, earlier.ask(cx).0.to_string());
                self.notes = earlier;
                self.missed = true;
                cx.defer(move |cx| spot.keep("limit", &limit, cx));
            }
            Got::Shown(_) => self.earlier = None,
            _ => {}
        }
    }

    fn fill(&mut self, notes: Option<&Notes>, clock: &Clock) {
        let items: Vec<_> = notes.iter().flat_map(|notes| &notes.items).collect();
        let (today, earlier) = alerts::by_day(&items, clock);
        self.rows = today.iter().chain(&earlier).map(|row| Shown::of(row, clock)).collect();
        self.lines.clear();
        let mut first = 0;
        for (words, rows) in [("Today", &today), ("Earlier", &earlier)] {
            if !rows.is_empty() {
                self.lines.push(Line::Heading(words));
                self.lines.extend((first..first + rows.len()).map(Line::Row));
            }
            first += rows.len();
        }
        let tall = |line: &Line| if matches!(line, Line::Heading(_)) { HEADING } else { row::HEIGHT };
        self.tops = stacked(self.lines.iter().map(tall));
        self.at = self.at.min(self.rows.len().saturating_sub(1));
    }

    fn key_of(&self, line: &Line) -> String {
        match line {
            Line::Heading(words) => (*words).into(),
            Line::Row(index) => self.rows[*index].id.to_string(),
        }
    }

    fn places(&self) -> Places {
        self.lines.iter().zip(&self.tops).map(|(line, top)| (self.key_of(line), *top)).collect()
    }

    fn top_of(&self, wanted: usize) -> f32 {
        let line = self.lines.iter().position(|line| matches!(line, Line::Row(index) if *index == wanted));
        line.and_then(|line| self.tops.get(line).copied()).unwrap_or_default()
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.list.is_focused(window) {
            return;
        }
        if let Some(to) = step(&event.keystroke, self.at, self.rows.len()) {
            cx.stop_propagation();
            self.at = to;
            self.show(window, cx);
            return cx.notify();
        }
        let Some(shown) = self.rows.get(self.at).cloned() else { return };
        let place = At::Under(self.strip.bounds_of(self.top_of(self.at), row::HEIGHT, window));
        if row::key(&shown, &event.keystroke, place, window, cx) {
            cx.stop_propagation();
        }
    }

    fn head(&self, notes: Option<&Notes>, space: Space, look: &Look) -> impl IntoElement + use<> {
        let narrow = space.narrow();
        let all = if space.page < TIGHT { "Read all" } else { "Mark all read" };
        let unread = notes.map_or(0, |notes| notes.unread);
        let last = notes.map_or(0, |notes| notes.last);
        let any = !self.rows.is_empty();
        div()
            .min_h(u(56.))
            .mt(u(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(u(if narrow { 4. } else { 12. }))
            .child(
                div()
                    .id("page-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .aria_label("Notifications")
                    .title_words()
                    .text_color(look.text)
                    .child("Notifications"),
            )
            .child(div().flex_1().body_words().text_color(look.air).children(beyond_badge(unread)))
            .when(unread > 0, |line| {
                line.child(
                    button("read-all", all)
                        .name("Mark all read")
                        .on_click(move |_, _, cx| send::read(Which::Through(last), cx)),
                )
            })
            .when(any, |line| {
                let clear = button("clear", "Clear").plain().on_click(move |_, _, cx| send::clear(last, cx));
                line.child(div().flex_none().mr(u(-16.)).child(clear))
            })
    }

    fn nothing(&self, clock: &Clock, cx: &App) -> AnyElement {
        let side = self.side.read(cx);
        let hint = alerts::empty_hint(side.off(cx), side.next(clock, cx).is_some());
        let open = |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
            nav::open(Place::Schedule(Schedule { view: When::Coming, ..Schedule::default() }), window, cx);
        };
        empty("bell", "Nothing new yet")
            .line(hint)
            .button(button("open-schedule", "Open schedule").main().on_click(open))
            .into_any_element()
    }

    fn feed(&self, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        let lit = self.list.is_focused(window) && window.last_input_was_keyboard();
        let tight = Space::of(window).content < 440.;
        let drawn = self.strip.seen(&self.tops, window).map(|line| {
            let (child, height) = match &self.lines[line] {
                Line::Heading(words) => (
                    div()
                        .id(*words)
                        .role(Role::Heading)
                        .aria_label(*words)
                        .pt(u(12.))
                        .strong_words()
                        .text_color(look.muted)
                        .child(*words)
                        .into_any_element(),
                    HEADING,
                ),
                Line::Row(index) => {
                    (row::draw(&self.rows[*index], lit && *index == self.at, true, tight, cx), row::HEIGHT)
                }
            };
            at(self.tops[line], height, self.moves.put(&self.key_of(&self.lines[line]), child))
        });
        let drawn: Vec<_> = drawn.collect();
        div()
            .id("notes")
            .role(Role::List)
            .aria_label("Notifications")
            .track_focus(&self.list)
            .tab_index(0)
            .on_key_down(cx.listener(Self::key))
            .child(self.strip.draw(self.tops.last().copied().unwrap_or_default(), drawn))
            .test_support()
            .into_any_element()
    }

    fn foot(&self, got: &Got<Notes>, look: &Look, cx: &Context<Self>) -> Option<AnyElement> {
        let limit = self.notes.ask(cx).0;
        let loading = matches!(got, Got::Old(_, Why::Before));
        let loaded = if self.rows.is_empty() { 0 } else { self.most.1 };
        if loading || loaded >= limit && limit < MOST {
            let more = button("show-older", if loading { "Loading…" } else { "Show older" })
                .busy(loading)
                .on_click(cx.listener(|page, _, _, cx| page.older(cx)));
            let missed = self.missed.then(|| div().small_words().text_color(look.muted).child(OLDER_FAILED));
            let line = div().flex().flex_wrap().items_center().gap(u(12.)).child(more).children(missed);
            return Some(line.into_any_element());
        }
        let words = || div().small_words().text_color(look.muted).child(NEWEST_ONLY).into_any_element();
        (loaded >= MOST).then(words)
    }

    fn main(&self, got: &Got<Notes>, clock: &Clock, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        let again = || cx.listener(|page: &mut Self, _, _, cx| page.notes.again(cx));
        let stale = matches!(got, Got::Old(_, Why::Failed(_)));
        let body = match got {
            Got::Loading => {
                let rows = skeleton("notes-wait").rows(row::HEIGHT, (80., 45.), 8);
                div().pt(u(HEADING)).child(rows).into_any_element()
            }
            Got::Failed(fault) => empty(BROKEN, "Couldn't load notifications")
                .line(SharedString::from(fault.words.clone()))
                .button(button("notes-again", "Try again").main().on_click(again()))
                .into_any_element(),
            Got::Away => empty(BROKEN, "Couldn't load notifications")
                .line("Yoru isn't answering.")
                .button(button("notes-again", "Try again").main().on_click(again()))
                .into_any_element(),
            _ if self.rows.is_empty() => self.nothing(clock, cx),
            _ => self.feed(look, window, cx),
        };
        let old = stale.then(|| {
            let old = notice("notes-old", Tone::Wait, REFRESH_FAILED)
                .button(button("notes-again", "Try again").on_click(again()));
            div().pb(u(16.)).child(old)
        });
        div().flex().flex_col().child(slot("old", old)).child(body).into_any_element()
    }

    fn follow_scroll(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.track.come_back(&mut self.back_to, !self.rows.is_empty(), window);
        let offset = self.track.offset();
        let (spot, waits) = (self.spot, self.back_to.waits());
        cx.defer(move |cx| {
            spot.top(Top { stage: false, scrolled: offset < 0. }, cx);
            if !waits {
                spot.scrolled_to(Scroll { row: 0, offset }, cx);
            }
        });
    }
}

impl Focusable for Notifications {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Notifications {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.track.glide()]
    }

    fn shown_again(&mut self, _: &Place, _: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.notes.again(cx);
        self.side.update(cx, |side, cx| side.again(cx));
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.track.to_top(window, cx)
    }
}

impl Render for Notifications {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let space = Space::of(window);
        let clock = clock();
        self.settle_older(cx);
        let got = self.notes.look(cx);
        let notes = got.data().cloned();
        let old = self.places();
        self.fill(notes.as_deref(), &clock);
        if cx.reduce_motion() || window.last_input_was_keyboard() {
            self.moves.stop();
        } else {
            let new = self.places();
            self.moves.start(&old, &new, 0.);
        }
        if self.moves.running() {
            window.request_animation_frame();
        }
        let limit = self.notes.ask(cx).0;
        let before = if self.most.0 == limit { self.most.1 } else { 0 };
        self.most = (limit, before.max(notes.as_ref().map_or(0, |notes| notes.items.len() as i64)));
        self.follow_scroll(window, cx);
        let two = beside(space);
        let aside = match space.class {
            Class::XL => 400.,
            _ if space.content >= 1500. => 340.,
            _ => 300.,
        };
        let head = self.head(notes.as_deref(), space, &look);
        let foot = self.foot(&got, &look, cx).map(|foot| self.track.hold("foot", foot, window, cx).pt(u(16.)));
        let main = div().child(self.main(&got, &clock, &look, window, cx)).children(foot);
        let body = if two {
            div()
                .flex()
                .items_start()
                .gap(u(40.))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(u(8.)).child(head).child(main))
                .child(div().flex_none().w(u(aside)).pt(u(16.)).child(self.side.clone()))
        } else {
            let under = div().flex().flex_col().gap(u(16.)).child(self.side.clone()).child(main);
            div().flex().flex_col().gap(u(8.)).child(head).child(under)
        };
        let content =
            div().w_full().pt(u(BAR)).pb(u(64. + below(cx))).pl(u(space.left())).pr(u(space.class.side())).child(body);
        div()
            .id("notifications")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::page_key))
            .relative()
            .size_full()
            .child(self.track.draw("notes-scroll", content))
            .test_support()
    }
}
