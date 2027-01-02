mod card;
mod coming;
mod feed;
mod lines;
mod span;
mod week;

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Bounds, Context, Entity, FocusHandle, Focusable, KeyDownEvent, Pixels, Role, ScrollHandle,
    SharedString, Subscription, WeakEntity, Window, canvas, div, point, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::scroll::Scrollbar;

use self::coming::AlertsPanel;
use self::feed::{AWAY, COMING_MINE, Feed, OUT_MINE, State, Told, View};
use self::lines::{Key, Lines, What};
use self::span::{Span, beside, blocks, side, spans};
use self::week::Columns;
use super::Page;
use super::browse::plan::{self, Plan};
use super::settings::own;
use crate::actions::{self, Episode, Thing};
use crate::frame::glow::glow;
use crate::look::{self, Words, u};
use crate::nav::{self, Spot, Top};
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{notice, page_tabs, segments, skeleton, toggle_pill};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::layers::{self, At};
use crate::parts::settle::{settle, takes_over};
use crate::parts::{BAR, Space, below};
use crate::rules::schedule::{Control, control, week_of};
use crate::server::live::Reach;
use crate::server::schedule::{Aired, Schedule as Week};
use crate::state::places::{self, Place, Range, Watch, When};
use crate::state::tabs::Scroll;
use crate::state::{store, undo};

const VIEW: &str = "yoru.schedule.view";
const LAYOUT: &str = "yoru.schedule.layout";
const OPEN: &str = "open";
const NEAR: f32 = 8.;
const AFTER: f32 = 72.;
const UNDER: f32 = 12.;
const WEEK_FROM: f32 = 1100.;
const BOTH_FROM: f32 = 2300.;
const LIST_MOST: f32 = 1100.;
const BESIDE_GAP: f32 = 40.;
const PANEL: f32 = 360.;
const RANGES: [(Range, &str); 3] = [(Range::Day, "Last day"), (Range::ThreeDays, "3 days"), (Range::Week, "Week")];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Laid {
    pin_top: f32,
    pin_tall: f32,
    body_top: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Out,
    List,
    ListAndSide,
    ListAndWeek,
    Week,
}

#[derive(Clone, Debug, PartialEq)]
enum Aim {
    Start,
    Day(String),
    Place(f32),
}

pub struct Schedule {
    spot: Spot,
    place: places::Schedule,
    coming: bool,
    weekly: bool,
    feed: Entity<Feed>,
    view: Rc<View>,
    grid: Plan,
    spans: Vec<Span>,
    lines: Lines,
    slip: Option<lines::Slip>,
    columns: Columns,
    open: HashSet<String>,
    shaped: Option<(Space, Shape)>,
    laid: Rc<Cell<Laid>>,
    card_at: usize,
    line_at: usize,
    week_at: (usize, usize),
    focus: FocusHandle,
    strip_focus: FocusHandle,
    strip_scroll: ScrollHandle,
    strip_shown: Cell<Option<usize>>,
    list_focus: FocusHandle,
    week_focus: FocusHandle,
    scroll: ScrollHandle,
    glide: Glide,
    beside: ScrollHandle,
    beside_glide: Glide,
    aim: Option<Aim>,
    week_shown: bool,
    told: f32,
    top: Option<Top>,
    alerts_at: Rc<Cell<Bounds<Pixels>>>,
    _watching: Vec<Subscription>,
}

fn beside_list(space: Space) -> f32 {
    space.content - LIST_MOST - BESIDE_GAP
}

fn shape_of(space: Space, coming: bool, weekly: bool) -> Shape {
    match (coming, space.content) {
        (false, _) => Shape::Out,
        (_, content) if content >= BOTH_FROM => Shape::ListAndWeek,
        (_, content) if content < WEEK_FROM => Shape::List,
        _ if weekly => Shape::Week,
        _ => Shape::ListAndSide,
    }
}

fn list_width(space: Space, shape: Shape) -> f32 {
    match shape {
        Shape::ListAndSide => space.content - coming::ASIDE - BESIDE_GAP,
        Shape::ListAndWeek => LIST_MOST,
        _ => space.content,
    }
}

fn shows_coming(place: &places::Schedule, cx: &App) -> bool {
    match place.view {
        When::Out => false,
        When::Coming => true,
        When::LastUsed => own::get(VIEW, cx) != "out",
    }
}

fn keep_own(key: &str, value: &str, cx: &mut App) {
    if let Err(words) = own::set(key, value, cx) {
        undo::warn(words, None, cx);
    }
}

impl Schedule {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let place = match place {
            Place::Schedule(place) => place.clone(),
            _ => places::Schedule::default(),
        };
        let settings = own::install(cx);
        let coming = shows_coming(&place, cx);
        let hours = place.range.hours();
        let feed = cx.new(|cx| Feed::new(coming, hours, cx));
        let watching = vec![
            cx.observe_in(&feed, window, |page, _, window, cx| page.settle(window, cx)),
            cx.observe(&settings, |_, _, cx| cx.notify()),
            cx.observe_in(&nav::yoru(cx), window, |page, _, window, cx| page.rest(window, cx)),
        ];
        let kept = spot.scroll(cx).offset;
        let open = spot.note(OPEN, cx).split(',').filter(|date| !date.is_empty()).map(String::from).collect();
        let aim = match (kept > 0., place.day.is_empty()) {
            (true, _) => Aim::Place(kept),
            (_, false) => Aim::Day(place.day.clone()),
            _ => Aim::Start,
        };
        let (scroll, beside) = (ScrollHandle::new(), ScrollHandle::new());
        let mut page = Self {
            spot,
            place,
            coming,
            weekly: own::get(LAYOUT, cx) != "day",
            view: feed.read(cx).view(),
            feed,
            grid: Plan::default(),
            spans: Vec::new(),
            slip: None,
            lines: Lines::default(),
            columns: Columns::default(),
            open,
            shaped: None,
            laid: Rc::default(),
            card_at: 0,
            line_at: 0,
            week_at: (0, 0),
            focus: cx.focus_handle(),
            strip_focus: cx.focus_handle().tab_stop(true),
            strip_scroll: ScrollHandle::new(),
            strip_shown: Cell::default(),
            list_focus: cx.focus_handle().tab_stop(true),
            week_focus: cx.focus_handle().tab_stop(true),
            glide: Glide::new(scroll.clone(), Axis::Vertical),
            scroll,
            beside_glide: Glide::new(beside.clone(), Axis::Vertical),
            beside,
            aim: Some(aim),
            week_shown: false,
            told: 0.,
            top: None,
            alerts_at: Rc::default(),
            _watching: watching,
        };
        page.settle(window, cx);
        page
    }

    fn week(&self) -> Option<Arc<Week>> {
        self.view.coming.week.clone()
    }

    fn rest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let yoru = nav::yoru(cx);
        let yoru = yoru.read(cx);
        let here = yoru.tabs(yoru.window_of(window)).entry().id == self.spot.entry;
        self.feed.update(cx, |feed, cx| feed.here(here, cx));
    }

    fn one(window: &Window) -> f32 {
        f32::from(window.rem_size()) / 16.
    }

    fn seen(&self, window: &Window) -> f32 {
        -f32::from(self.scroll.offset().y) / Self::one(window)
    }

    fn see(&self, place: f32, window: &Window) {
        self.scroll.set_offset(point(px(0.), px(-place.max(0.) * Self::one(window))));
    }

    fn glide_to(&self, place: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.glide.go(-place.max(0.) * Self::one(window), cx.entity_id(), window, cx);
    }

    fn under_pin(&self) -> f32 {
        BAR + self.laid.get().pin_tall
    }

    fn days_seen(&self, days: &[crate::server::schedule::Day], window: &Window) -> Vec<(Key, f32)> {
        let from = self.seen(window) + self.under_pin() - self.laid.get().body_top;
        if from <= 0. || self.aim.is_some() || self.shaped.is_none_or(|(_, shape)| shape == Shape::Week) {
            return Vec::new();
        }
        let seen = self.lines.seen(from, from + Space::of(window).height);
        seen.filter_map(|at| Some((self.lines.key(at, days)?, self.lines.all[at].top))).collect()
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.week();
        let days = before.as_ref().map_or(&[][..], |week| &week.days);
        let seen = if self.coming { self.days_seen(days, window) } else { Vec::new() };
        let at = self.lines.key(self.line_at, days);
        let card = self.view.out.cards.get(self.card_at).map(|card| card.id);
        let mine = self.view.mine;
        self.view = self.feed.read(cx).view();
        self.shape(window);
        let after = self.week();
        let days = after.as_ref().map_or(&[][..], |week| &week.days);
        let by = self.lines.moved_by(&seen, days);
        if by != 0. && self.view.mine == mine {
            self.see(self.seen(window) + by, window);
        }
        let first = self.lines.first().unwrap_or(0);
        self.line_at = at.and_then(|key| self.lines.find(&key, days)).unwrap_or(first);
        let cards = &self.view.out.cards;
        let same = card.and_then(|id| cards.iter().position(|card| card.id == id));
        self.card_at = same.unwrap_or(0);
        if self.columns.place(self.week_at).is_none() {
            self.week_at = self.columns.first().unwrap_or_default();
        }
        cx.notify();
    }

    fn shape(&mut self, window: &Window) {
        let space = Space::of(window);
        let (columns, width, tall) = card::wide(beside(space));
        let (days, aside) = (&self.view.out.blocks, side(space) > 0.);
        self.grid = Plan::with(&blocks(days, aside), columns, width, tall);
        self.spans = spans(days, &self.grid, aside);
        self.slip = None;
        let week = self.week();
        let days = week.as_ref().map_or(&[][..], |week| &week.days);
        let lines = if self.view.mine { Lines::of_own } else { Lines::of };
        self.lines = lines(days, &self.open, &self.view.clock);
        let shape = shape_of(space, self.coming, self.weekly);
        let wide = if shape == Shape::ListAndWeek { beside_list(space) } else { space.content };
        let shown = matches!(shape, Shape::Week | Shape::ListAndWeek);
        let lines = |item: &Aired| if shown { week::title_lines(&item.title, wide, window) } else { 1 };
        self.columns = Columns::of(days, &self.view.clock, lines);
        self.shaped = Some((space, shape));
    }

    fn set_place(&mut self, place: places::Schedule, window: &mut Window, cx: &mut Context<Self>) {
        if self.place != place {
            self.place = place.clone();
            nav::change(Place::Schedule(place), window, cx);
        }
    }

    fn pick_side(&mut self, coming: bool, window: &mut Window, cx: &mut Context<Self>) {
        keep_own(VIEW, if coming { "coming" } else { "out" }, cx);
        self.turn(coming, window, cx);
        let view = if coming { When::Coming } else { When::Out };
        self.set_place(places::Schedule { view, ..self.place.clone() }, window, cx);
    }

    fn turn(&mut self, coming: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.coming != coming {
            self.coming = coming;
            self.aim = Some(Aim::Start);
            self.week_shown = false;
            self.see(0., window);
        }
        let hours = self.place.range.hours();
        self.feed.update(cx, |feed, cx| feed.show(coming, hours, cx));
        self.shape(window);
        cx.notify();
    }

    fn pick_range(&mut self, range: Range, window: &mut Window, cx: &mut Context<Self>) {
        self.set_place(places::Schedule { range, ..self.place.clone() }, window, cx);
        self.see(0., window);
        self.turn(self.coming, window, cx);
    }

    fn pick_layout(&mut self, weekly: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.weekly = weekly;
        self.week_shown = false;
        keep_own(LAYOUT, if weekly { "week" } else { "day" }, cx);
        self.see(0., window);
        self.shape(window);
        cx.notify();
    }

    fn only_mine(&mut self, on: bool, cx: &mut Context<Self>) {
        let key = if self.coming { COMING_MINE } else { OUT_MINE };
        actions::pref_change(0, key, if on { "true" } else { "false" }, cx).send(cx);
    }

    fn quiet(&self, day: &crate::server::schedule::Day) -> bool {
        self.view.mine && !day.today && !lines::worth_opening(day)
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        if matches!(store::here(cx).read(cx).reach(), Reach::Away) {
            store::try_again(cx);
        }
        self.feed.update(cx, |feed, cx| feed.again(cx));
    }

    fn unfold(&mut self, date: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open.remove(date) {
            self.open.insert(date.to_string());
        }
        let open: Vec<&str> = self.open.iter().map(String::as_str).collect();
        self.spot.keep(OPEN, &open.join(","), cx);
        let before = self.lines.height;
        self.shape(window);
        if let Some(week) = self.week()
            && let Some(at) = week.days.iter().position(|day| day.date == date)
        {
            let fold = |line: &lines::Line| line.day == at && matches!(line.what, What::Fold { .. });
            let first = self.lines.first().unwrap_or(0);
            self.line_at = self.lines.all.iter().position(fold).unwrap_or(first);
            let (passed, by) = (!week.days[..=at].iter().any(|day| day.today), self.lines.height - before);
            let still = cx.reduce_motion() || window.last_input_was_keyboard();
            self.slip = (!still).then(|| self.lines.slip(at, passed, self.open.contains(date), by));
        }
        cx.notify();
    }

    fn day_place(&self, at: usize, days: &[crate::server::schedule::Day]) -> f32 {
        let today = days.iter().position(|day| day.today).unwrap_or(0);
        let folded = days[..today].iter().all(|day| !self.open.contains(&day.date));
        if at == today && folded {
            return 0.;
        }
        let top = self.lines.day_top(at).unwrap_or(0.);
        self.laid.get().body_top + top - self.under_pin() - UNDER
    }

    fn pick_day(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(week) = self.week() else { return };
        let Some(day) = week.days.get(at).filter(|day| !self.quiet(day)) else { return };
        let today = week.days.iter().position(|day| day.today).unwrap_or(0);
        if at < today && !self.open.contains(&day.date) {
            self.unfold(&day.date, window, cx);
        }
        self.glide_to(self.day_place(at, &week.days), window, cx);
        let first = |line: &lines::Line| line.day == at && matches!(line.what, What::Row { .. });
        if let Some(line) = self.lines.all.iter().position(first) {
            self.line_at = line;
        }
        let date = if day.today { String::new() } else { day.date.clone() };
        self.set_place(places::Schedule { day: date, ..self.place.clone() }, window, cx);
        cx.notify();
    }

    fn shown_day(&self, window: &Window) -> usize {
        let from = self.seen(window) + self.under_pin() - self.laid.get().body_top;
        self.lines.day_at(from.max(0.) + What::Fold { count: 0, open: false }.tall() + 20.)
    }

    fn strip_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, count) = (event.keystroke.key.as_str(), self.week().map_or(0, |week| week.days.len()));
        if event.keystroke.modifiers.modified() || count == 0 {
            return;
        }
        let at = self.shown_day(window);
        let week = self.week();
        let open = |at: &usize| week.as_ref().is_some_and(|week| !self.quiet(&week.days[*at]));
        let to = match key {
            "left" => (0..at.min(count)).rev().find(open).unwrap_or(at),
            "right" => (at + 1..count).find(open).unwrap_or(at),
            "home" => (0..count).find(open).unwrap_or(at),
            "end" => (0..count).rev().find(open).unwrap_or(at),
            "down" | "enter" => {
                cx.stop_propagation();
                self.list_focus.focus(window, cx);
                return cx.notify();
            }
            _ => return,
        };
        cx.stop_propagation();
        self.pick_day(to, window, cx);
    }

    fn list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !self.list_focus.is_focused(window) {
            return;
        }
        let used = if self.coming { self.line_key(press, window, cx) } else { self.card_key(press, window, cx) };
        if used {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn card_key(&mut self, press: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let page = ((Space::of(window).height - BAR) / self.grid.row()).floor() as isize;
        let step = plan::step(&press.key, page).filter(|_| !press.modifiers.modified());
        let Some(step) = step.filter(|_| !self.view.out.cards.is_empty()) else {
            let view = self.view.clone();
            return view.out.cards.get(self.card_at).is_some_and(|card| card.key(press, window, cx));
        };
        self.card_at = self.grid.step(self.card_at, step);
        if let Some((_, top, tall)) = self.grid.place(self.card_at) {
            let above = if self.card_at < self.grid.columns { 200. } else { 56. };
            self.bring(top - above, tall + above, window, cx);
        }
        true
    }

    fn line_key(&mut self, press: &gpui::Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(week) = self.week() else { return false };
        let plain = !press.modifiers.modified();
        let page = ((Space::of(window).height - self.under_pin()) / lines::ROW).floor() as usize;
        if plain && let Some(to) = self.lines.step(self.line_at, &press.key, page.saturating_sub(1)) {
            self.line_at = to;
            let line = self.lines.all[to];
            let above = if self.lines.step(to, "up", 1).is_none() { 200. } else { 48. };
            self.bring(line.top - above, line.what.tall() + above, window, cx);
            return true;
        }
        if plain && press.key == "up" && !self.lines.all.is_empty() {
            self.strip_focus.focus(window, cx);
            return true;
        }
        let Some(line) = self.lines.all.get(self.line_at).copied() else { return false };
        let Some(day) = week.days.get(line.day) else { return false };
        match line.what {
            What::Fold { .. } if plain && matches!(press.key.as_str(), "enter" | "space" | "left" | "right") => {
                self.unfold(&day.date, window, cx);
                true
            }
            What::Row { item, .. } => day.items.get(item).is_some_and(|item| self.item_key(item, press, window, cx)),
            _ => false,
        }
    }

    fn item_key(&self, item: &Aired, press: &gpui::Keystroke, window: &mut Window, cx: &mut App) -> bool {
        if card::open_by_key(item.anime_id, press, window, cx) {
            return true;
        }
        let plain = !press.modifiers.modified();
        let thing = Thing::from(Episode::airing(item));
        match press.key.as_str() {
            "p" if plain && matches!(control(item, &self.view.clock), Control::Play { .. } | Control::Watched) => {
                nav::play(Watch::new(item.anime_id, item.episode), window, cx);
                true
            }
            "a" if plain => !self.view.alerts_off && card::alert_by_key(&thing, press, window, cx),
            _ => actions::key(&thing, press, window, cx),
        }
    }

    fn week_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        let Some(week) = self.week().filter(|_| self.week_focus.is_focused(window)) else { return };
        let plain = !press.modifiers.modified();
        if plain && let Some(to) = self.columns.step(self.week_at, &press.key) {
            self.week_at = to;
            self.bring_card(window, cx);
            cx.stop_propagation();
            return cx.notify();
        }
        let (day, at) = self.week_at;
        let item = week_of(&week.days).get(day).and_then(|day| day.items.get(at));
        if item.is_some_and(|item| self.item_key(item, press, window, cx)) {
            cx.stop_propagation();
        }
    }

    fn bring(&mut self, top: f32, tall: f32, window: &mut Window, cx: &mut Context<Self>) {
        let (space, seen) = (Space::of(window), self.seen(window));
        let top = self.laid.get().body_top + top;
        let above = top - self.under_pin();
        let below = top + tall + 16. + below(cx) - space.height;
        if seen > above {
            self.glide_to(above, window, cx);
        } else if seen < below {
            self.glide_to(below.min(above), window, cx);
        }
    }

    fn bring_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((top, tall)) = self.columns.place(self.week_at) else { return };
        if self.shaped.is_some_and(|(_, shape)| shape == Shape::Week) {
            let above = if top < 20. { 200. } else { 8. };
            return self.bring(top - above, tall + above, window, cx);
        }
        let one = Self::one(window);
        let seen = -f32::from(self.beside.offset().y) / one;
        let room = f32::from(self.beside.bounds().size.height) / one;
        let to = if seen > top - 8. {
            top - 8.
        } else if seen + room < top + tall + 16. {
            top + tall + 16. - room
        } else {
            return;
        };
        self.beside_glide.go(-to.max(0.) * one, cx.entity_id(), window, cx);
    }

    fn page_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let page = (Space::of(window).height - self.under_pin()) * 0.85;
        let seen = self.seen(window);
        let place = match event.keystroke.key.as_str() {
            "pagedown" => seen + page,
            "pageup" => seen - page,
            "home" => 0.,
            "end" => f32::MAX / 4.,
            _ => return,
        };
        self.glide_to(place, window, cx);
        cx.stop_propagation();
    }

    fn take_aim(&mut self, shape: Shape, window: &mut Window) {
        if self.laid.get().body_top == 0. {
            return;
        }
        let shown = if self.coming { &self.view.coming.told.state } else { &self.view.out.told.state };
        if *shown != State::Shown {
            return;
        }
        let week = self.week();
        let days = week.as_ref().map_or(&[][..], |week| &week.days);
        match self.aim.take() {
            Some(Aim::Place(place)) => self.see(place, window),
            Some(Aim::Day(date)) if shape != Shape::Week => {
                if let Some(at) = days.iter().position(|day| day.date == date) {
                    let today = days.iter().position(|day| day.today).unwrap_or(0);
                    if at < today {
                        self.open.insert(date);
                        self.shape(window);
                    }
                    self.see(self.day_place(at, days), window);
                }
            }
            Some(Aim::Start) if shape == Shape::Week => self.see(self.next_in_week(days, window), window),
            _ => {}
        }
        if shape == Shape::ListAndWeek && !self.week_shown {
            self.week_shown = true;
            let one = Self::one(window);
            let room = f32::from(self.beside.bounds().size.height) / one;
            if let Some((top, tall)) = self.next_card(days).filter(|(top, tall)| room > 0. && top + tall > room) {
                let to = top + tall / 2. - room / 2.;
                self.beside.set_offset(point(px(0.), px(-to.max(0.) * one)));
            }
        }
    }

    fn next_card(&self, days: &[crate::server::schedule::Day]) -> Option<(f32, f32)> {
        let next = coming::next_of(days, &self.view.clock)?;
        week_of(days).iter().enumerate().find_map(|(at, day)| {
            let item = day.items.iter().position(|item| std::ptr::eq(item, next))?;
            self.columns.place((at, item))
        })
    }

    fn next_in_week(&self, days: &[crate::server::schedule::Day], window: &Window) -> f32 {
        let (height, body) = (Space::of(window).height, self.laid.get().body_top);
        match self.next_card(days) {
            Some((top, tall)) if body + top + tall > height => body + top + tall / 2. - height / 2.,
            _ => 0.,
        }
    }

    fn tell_frame(&mut self, seen: f32, cx: &mut Context<Self>) {
        let (spot, top) = (self.spot, Top { stage: false, scrolled: seen > NEAR });
        if self.top.replace(top) != Some(top) {
            cx.defer(move |cx| spot.top(top, cx));
        }
        if self.aim.is_none() && (self.told - seen).abs() > 0.5 {
            self.told = seen;
            cx.defer(move |cx| spot.scrolled_to(Scroll { row: 0, offset: seen }, cx));
        }
    }

    fn measure(&self, set: fn(&mut Laid, f32, f32), page: WeakEntity<Self>) -> impl IntoElement + use<> {
        let (laid, scroll) = (self.laid.clone(), self.scroll.clone());
        canvas(
            move |bounds, window, _| {
                let one = Self::one(window);
                let top = f32::from(bounds.top() - scroll.bounds().top() - scroll.offset().y) / one;
                let mut now = laid.get();
                set(&mut now, top, f32::from(bounds.size.height) / one);
                let before = laid.replace(now);
                let far = |a: f32, b: f32| (a - b).abs() > 0.5;
                if far(before.pin_top, now.pin_top)
                    || far(before.pin_tall, now.pin_tall)
                    || far(before.body_top, now.body_top)
                {
                    window.on_next_frame(move |_, cx| {
                        page.update(cx, |_, cx| cx.notify()).ok();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    fn head(&self, shape: Shape, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx);
        let title = div()
            .id("page-title")
            .role(Role::Heading)
            .aria_level(1)
            .aria_label("Schedule")
            .title_words()
            .text_color(look.text)
            .child("Schedule");
        let here = matches!(shape, Shape::List | Shape::ListAndWeek | Shape::Week);
        let week = self.view.coming.whole.clone().filter(|_| here);
        let alerts = week.map(|week| {
            let count = if self.view.alerts_off { 0 } else { coming::alerted(&week.days, &self.view.clock) };
            let words = if count > 0 { format!("Alerts this week · {count}") } else { "Alerts this week".into() };
            let (at, place) = (self.alerts_at.clone(), self.alerts_at.clone());
            let measured = canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {}).absolute().inset_0();
            let open = cx.listener(move |_, _, window, cx| {
                let own = cx.entity();
                let panel = cx.new(|cx| AlertsPanel::new(own, cx));
                layers::panel("Your alerts this week", panel, At::UnderRight(place.get()), PANEL, window, cx);
            });
            let button = button("your-alerts", words).icon("bell").opens(false).on_click(open);
            div().relative().flex_none().child(measured).child(button)
        });
        div().h(u(56.)).flex().items_center().justify_between().gap(u(12.)).child(title).children(alerts)
    }

    fn tools(&self, space: Space, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let out = match self.view.out.unwatched {
            0 => "Out now".to_string(),
            count => format!("Out now · {count} unwatched"),
        };
        let page = cx.weak_entity();
        let (side, mine, range, layout) = (page.clone(), page.clone(), page.clone(), page);
        let tabs = page_tabs("side", "Schedule", self.coming).tab(false, out).tab(true, "Coming up").on_change(
            move |coming, window, cx| {
                side.update(cx, |page, cx| page.pick_side(coming, window, cx)).ok();
            },
        );
        let only = toggle_pill("only-mine", "Only my list", self.view.mine).on_change(move |on, _, cx| {
            mine.update(cx, |page, cx| page.only_mine(on, cx)).ok();
        });
        let beside = if !self.coming {
            let mut all = segments("range", "How far back", self.place.range);
            for (value, name) in RANGES {
                all = all.part(value, name);
            }
            let change = move |picked, window: &mut Window, cx: &mut App| {
                range.update(cx, |page, cx| page.pick_range(picked, window, cx)).ok();
            };
            Some(all.on_change(change).into_any_element())
        } else if (WEEK_FROM..BOTH_FROM).contains(&space.content) {
            let all = segments("layout", "Schedule view", self.weekly).part(false, "Day").part(true, "Week").on_change(
                move |weekly, window, cx| {
                    layout.update(cx, |page, cx| page.pick_layout(weekly, window, cx)).ok();
                },
            );
            Some(all.into_any_element())
        } else {
            None
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(u(16.))
            .gap_y(u(12.))
            .child(div().flex_1().min_w(u(300.)).flex().child(div().min_w_0().child(tabs)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .max_w_full()
                    .items_center()
                    .gap(u(if space.content < 400. { 8. } else { 12. }))
                    .child(only)
                    .children(beside),
            )
    }

    fn notes(&self, told: &Told, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes = Vec::new();
        let mut warn = |id: &'static str, words: &'static str| {
            let again = cx.listener(|page, _, _, cx| page.try_again(cx));
            let told = notice(id, Tone::Wait, words).button(button("again", "Try again").on_click(again));
            notes.push(told.into_any_element());
        };
        if let Some(words) = told.old {
            warn("not-refreshed", words);
        } else if told.partial {
            warn("some-missing", "Some days couldn't load.");
        }
        if self.coming && self.view.alerts_off {
            let on = cx.listener(|_, _, _, cx| {
                actions::pref_change(0, "notify.enabled", "true", cx).send(cx);
            });
            let told = notice("alerts-off", Tone::Plain, coming::ALERTS_OFF)
                .icon("bell-off")
                .button(button("alerts-on", "Turn alerts on").on_click(on));
            notes.push(told.into_any_element());
        }
        notes
    }

    fn failed(&self, words: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let (title, line) = match words.as_ref() {
            AWAY => (AWAY, "The schedule comes back as soon as it does.".into()),
            _ => ("Couldn't load this", words.clone()),
        };
        let again = cx.listener(|page, _, _, cx| page.try_again(cx));
        let more = button("try-again", "Try again").main().on_click(again);
        empty("cloud-off", title).line(line).button(more).into_any_element()
    }

    fn out(&self, space: Space, from: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let out = &self.view.out;
        match &out.told.state {
            State::Loading => return self.waiting(space),
            State::Failed(words) => return self.failed(words, cx),
            State::Shown if out.cards.is_empty() && out.told.faded => return self.waiting(space),
            State::Shown if out.cards.is_empty() => return self.nothing_out(cx),
            State::Shown => {}
        }
        let look = look::of(cx).clone();
        let focused = self.list_focus.is_focused(window);
        let drawn = self.grid.seen(from - self.grid.row(), from + space.height + self.grid.row());
        let cards: Vec<AnyElement> = drawn
            .filter_map(|at| {
                let (card, (left, top, _)) = (out.cards.get(at)?, self.grid.place(at)?);
                let name = SharedString::from(format!("out-{at}"));
                let card = card.draw(name, self.grid.width, focused && at == self.card_at, &look);
                Some(div().absolute().left(u(side(space) + left)).top(u(top)).child(card).into_any_element())
            })
            .collect();
        let near = |span: &&Span| span.seen(from - 100., from + space.height + 100.);
        let heads: Vec<_> = self
            .spans
            .iter()
            .filter(near)
            .filter_map(|span| Some(span.head(out.blocks.get(span.day)?, from, &look)))
            .collect();
        let rules: Vec<_> = self.spans.iter().filter(near).filter_map(|span| span.line(&look)).collect();
        div()
            .id("out-now")
            .role(Role::List)
            .aria_label("Out now")
            .test_support()
            .track_focus(&self.list_focus)
            .on_key_down(cx.listener(Self::list_key))
            .relative()
            .w(u(space.content))
            .h(u(self.grid.height))
            .when(out.told.faded, |all| all.opacity(0.5))
            .children(rules)
            .children(heads)
            .children(cards)
            .into_any_element()
    }

    fn waiting(&self, space: Space) -> AnyElement {
        if !self.coming {
            let rows = (space.height / self.grid.row()).ceil() as usize;
            let grey = skeleton("grey").wide(self.grid.width, self.grid.columns * rows.max(1));
            return div().pl(u(side(space))).child(grey).into_any_element();
        }
        let shape = shape_of(space, self.coming, self.weekly);
        let up = div().mt(u(4. - UNDER));
        if shape == Shape::Week {
            return up.child(Self::week_waiting(space.content)).into_any_element();
        }
        let list = list_width(space, shape);
        let days = if shape == Shape::ListAndWeek { list } else { space.content };
        up.child(div().w(u(days)).child(skeleton("grey-days").block(None, coming::STRIP)))
            .child(div().h(u(4. + UNDER + lines::HEAD)))
            .child(div().w(u(list)).child(skeleton("grey-rows").rows(lines::ROW, (40., 56.), 8)))
            .into_any_element()
    }

    fn nothing_out(&self, cx: &mut Context<Self>) -> AnyElement {
        let out = &self.view.out;
        if out.told.partial {
            return div().into_any_element();
        }
        let hidden = out.line.is_some();
        let title =
            if hidden { "Nothing from your list has aired in this window" } else { "Nothing has aired in this window" };
        let mut told = empty("calendar-days", title);
        let wider = match self.place.range {
            Range::Day => Some((Range::ThreeDays, "Look back 3 days")),
            Range::ThreeDays => Some((Range::Week, "Look back a week")),
            Range::Week => None,
        };
        if let Some((range, words)) = wider {
            let look_back = cx.listener(move |page, _, window, cx| page.pick_range(range, window, cx));
            told = told.button(button("look-back", words).on_click(look_back));
        }
        if hidden {
            let all = cx.listener(|page, _, _, cx| page.only_mine(false, cx));
            told = told.button(button("every-show", "Show every show").on_click(all));
        }
        told.into_any_element()
    }

    fn list(&mut self, week: &Week, width: f32, from: f32, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let focused = self.list_focus.is_focused(window) && window.last_input_was_keyboard();
        self.slip.take_if(|slip| slip.left() <= 0.);
        let slip = self.slip.clone();
        let left = slip.as_ref().map_or(0., lines::Slip::left);
        let reach = slip.as_ref().map_or(0., |slip| slip.reach(left));
        if slip.is_some() {
            window.request_animation_frame();
        }
        let more = 300. + reach.abs();
        let drawn = self.lines.seen(from - more, from + Space::of(window).height + more);
        let lines: Vec<_> = drawn
            .map(|at| {
                let wide = width + 2. * coming::REACH;
                let line = self.line(at, &week.days, wide, focused && at == self.line_at, cx);
                let (moved, seen) = slip.as_ref().map_or((0., 1.), |slip| slip.moved(at, &self.lines.all[at], left));
                let top = self.lines.all[at].top + moved;
                div().absolute().left(u(-coming::REACH)).w(u(wide)).top(u(top)).opacity(seen).child(line)
            })
            .collect();
        div()
            .id("coming")
            .role(Role::List)
            .aria_label("Coming up")
            .test_support()
            .track_focus(&self.list_focus)
            .on_key_down(cx.listener(Self::list_key))
            .relative()
            .w(u(width))
            .h(u(self.lines.height - reach))
            .when(self.view.coming.told.faded, |all| all.opacity(0.5))
            .children(lines)
            .into_any_element()
    }

    fn pane(&self, shape: Shape, week: &Week, top: f32, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let space = Space::of(window);
        let tall = (space.height - top).max(0.);
        let inset = if shape == Shape::ListAndSide { coming::INSET } else { 0. };
        let (width, head, body) = match shape {
            Shape::ListAndSide => {
                let whole = self.view.coming.whole.as_deref().unwrap_or(week);
                (coming::ASIDE + 2. * inset, None, coming::your_alerts(&whole.days, &self.view, cx))
            }
            Shape::ListAndWeek => {
                let width = beside_list(space);
                let one = Self::one(window);
                let from = -f32::from(self.beside.offset().y) / one;
                let body = self.week_columns(&week.days, width, (from - 200., from + tall + 200.), window, cx);
                (width, Some(self.week_heads(&week.days, width, cx).into_any_element()), body)
            }
            _ => return None,
        };
        let pane = div()
            .tab_group()
            .tab_index(3)
            .absolute()
            .top(u(top))
            .right(u(space.class.side() - inset))
            .w(u(width))
            .h(u(tall))
            .flex()
            .flex_col()
            .children(head.map(|head| div().flex_none().h(u(week::HEAD)).child(head)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("beside")
                            .size_full()
                            .overflow_y_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.beside)
                            .child(div().pb(u(24. + below(cx))).child(body)),
                    )
                    .child(self.beside_glide.wheel()),
            );
        Some(pane.into_any_element())
    }
}

impl Focusable for Schedule {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Schedule {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.glide.clone()]
    }

    fn changed(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let Place::Schedule(place) = place else { return };
        if *place == self.place {
            return;
        }
        let day = place.day != self.place.day;
        self.place = place.clone();
        self.turn(shows_coming(place, cx), window, cx);
        if day {
            self.aim = Some(if place.day.is_empty() { Aim::Start } else { Aim::Day(place.day.clone()) });
        }
    }

    fn shown_again(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        self.changed(place, window, cx);
        self.rest(window, cx);
        cx.notify();
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.try_again(cx);
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let away = self.seen(window) > NEAR;
        if away {
            self.glide_to(0., window, cx);
        }
        away
    }
}

impl Render for Schedule {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let space = Space::of(window);
        let shape = shape_of(space, self.coming, self.weekly);
        if self.shaped != Some((space, shape)) {
            self.shape(window);
        }
        self.take_aim(shape, window);
        let (look, view, week) = (look::of(cx).clone(), self.view.clone(), self.week());
        let (seen, laid) = (self.seen(window).max(0.), self.laid.get());
        self.tell_frame(seen, cx);
        let from = seen - laid.body_top;
        let width = list_width(space, shape);
        let page = cx.weak_entity();
        let shown = view.coming.told.state == State::Shown;
        let pin = week.as_ref().filter(|_| self.coming && shown).map(|week| match shape {
            Shape::Week => self.week_heads(&week.days, space.content, cx).into_any_element(),
            _ => self.strip(&week.days, self.shown_day(window), window, cx),
        });
        let pin_width = match shape {
            Shape::ListAndWeek => width,
            _ if space.narrow() => space.content + space.class.side(),
            _ => space.content,
        };
        let pin = pin.map(|pin| {
            div()
                .tab_group()
                .tab_index(1)
                .w_full()
                .pl(u(space.left()))
                .py(u(4.))
                .child(div().w(u(pin_width)).child(pin))
        });
        let stuck = laid.pin_tall > 0. && laid.pin_top < seen + BAR && seen > 0. && pin.is_some();
        let holder = div()
            .relative()
            .w_full()
            .child(self.measure(|laid, top, tall| (laid.pin_top, laid.pin_tall) = (top, tall), page.clone()));
        let (holder, over) = if stuck {
            let over = pin.map(|pin| {
                let under = div().absolute().left_0().top(u(seen + BAR)).w_full().bg(look.page).border_b_1();
                under.border_color(look.line).child(glow(&look, 1.)).child(pin.relative()).block_mouse_except_scroll()
            });
            (holder.h(u(laid.pin_tall)), over)
        } else {
            (holder.children(pin), None)
        };
        let told = if self.coming { &view.coming.told } else { &view.out.told };
        let notes = self.notes(told, cx);
        let start = div()
            .tab_group()
            .tab_index(0)
            .w_full()
            .pt(u(BAR + 8.))
            .pb(u(8.))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .flex()
            .flex_col()
            .child(self.head(shape, cx))
            .child(div().pt(u(8.)).child(self.tools(space, cx)))
            .child(
                settle("notes", notes.len() as u64, {
                    let some = !notes.is_empty();
                    div().when(some, |all| all.pt(u(8.)).flex().flex_col().gap(u(8.)).children(notes))
                })
                .by_itself(),
            );
        let waits = match (self.coming, &told.state) {
            (_, State::Loading) => true,
            (true, State::Shown) => week.is_none(),
            (false, State::Shown) => view.out.cards.is_empty() && told.faded,
            (_, State::Failed(_)) => false,
        };
        let lit = takes_over(("main-here", usize::from(view.mine)), !waits, window, cx);
        let main = if !self.coming {
            self.out(space, from + BAR + UNDER, window, cx)
        } else {
            match (&view.coming.told.state, &week) {
                (State::Failed(words), _) => self.failed(words, cx),
                (State::Shown, Some(week)) if shape == Shape::Week => {
                    let range = (from - 200., from + space.height + 200.);
                    self.week_columns(&week.days, space.content, range, window, cx)
                }
                (State::Shown, Some(week)) => self.list(week, width, from, window, cx),
                _ => self.waiting(space),
            }
        };
        let last = self.lines.all.last().and_then(|line| self.lines.day_top(line.day)).unwrap_or(0.);
        let room = space.height - self.under_pin() - (self.lines.height - last) - UNDER;
        let least = AFTER + below(cx);
        let after = if self.coming && shape != Shape::Week && shown { room.max(least) } else { least };
        let body = div()
            .tab_group()
            .tab_index(2)
            .w_full()
            .pt(u(UNDER))
            .pb(u(after))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .child(div().relative().w_full().child(self.measure(|laid, top, _| laid.body_top = top, page)))
            .child(div().w_full().opacity(lit).child(main));
        let pane = week.as_ref().filter(|_| self.coming && shown && laid.body_top > 0.).and_then(|week| {
            let natural = if shape == Shape::ListAndWeek { laid.pin_top + 4. } else { laid.body_top };
            let least = if shape == Shape::ListAndWeek { BAR + 4. } else { self.under_pin() + UNDER };
            self.pane(shape, week, (natural - seen).max(least), window, cx)
        });
        div()
            .id("schedule")
            .tab_group()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::page_key))
            .relative()
            .size_full()
            .child(
                div()
                    .id("schedule-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .flex()
                            .flex_col()
                            .child(start)
                            .child(holder)
                            .child(body)
                            .children(over),
                    ),
            )
            .child(self.glide.wheel())
            .children(pane)
            .child(Scrollbar::vertical(&self.scroll))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_width_decides_what_stands_beside_the_list() {
        let shape = |width: f32, weekly: bool| shape_of(Space::new(width, 860.), true, weekly);
        assert_eq!(
            [900., 1360., 2560.].map(|width| shape(width, false)),
            [Shape::List, Shape::ListAndSide, Shape::ListAndWeek,]
        );
        assert_eq!(
            [900., 1360., 2560.].map(|width| shape(width, true)),
            [Shape::List, Shape::Week, Shape::ListAndWeek,]
        );
        assert_eq!(shape_of(Space::new(1360., 860.), false, true), Shape::Out);
    }

    #[test]
    fn the_list_leaves_room_for_the_column() {
        let width = |width: f32| {
            let space = Space::new(width, 860.);
            list_width(space, shape_of(space, true, false))
        };
        assert_eq!((width(1360.), width(1920.), width(2560.)), (860., 1420., 1100.));
    }
}
