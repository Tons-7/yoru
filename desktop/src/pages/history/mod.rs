mod draw;
mod keys;
mod lay;
mod time;

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, Subscription, Task, Window};
use gpui_kit::component::input::{InputEvent, InputState};

use self::lay::{Key, Line, Stop};
use self::time::Time;
use super::Page;
use super::library::roll::{self, Roll, Tuck};
use super::library::views::{self, View};
use crate::look::Class;
use crate::nav::{self, Spot};
use crate::parts::glide::Glide;
use crate::parts::moves::{Moves, Places};
use crate::parts::{Space, below, layers, on_phone};
use crate::rules::finding::Finder;
use crate::server::library::{Page as Paged, Shelved, Watched};
use crate::state::fetching::{HistoryPage, WholeLibrary};
use crate::state::places::{self, Place};
use crate::state::store::{self, Change, Look, Watch, Why, watch};
use crate::state::tabs::Scroll;

const PER_PAGE: i64 = 200;
const MOST_PAGES: usize = 100;
const TICK: Duration = Duration::from_secs(60);
const DOUBT: Duration = Duration::from_secs(3);
const ASK_AGAIN: Duration = Duration::from_secs(10);
const TYPED: Duration = Duration::from_millis(400);
const LOOK_AGAIN: Duration = Duration::from_millis(400);
const BESIDE: f32 = 300.;
const BETWEEN: f32 = 32.;

type Told = Vec<Option<Arc<Paged<Watched>>>>;

pub struct History {
    spot: Spot,
    focus: FocusHandle,
    text: String,
    pages: Vec<Watch<HistoryPage>>,
    told: Told,
    list: Watch<WholeLibrary>,
    finder: Option<(Arc<Vec<Shelved>>, Finder)>,
    query: Entity<InputState>,
    typing: Task<()>,
    time: Entity<Time>,
    all: Vec<Watched>,
    roll: Roll<Line>,
    tuck: Tuck,
    moves: Moves,
    open: BTreeSet<Key>,
    at: Option<Stop>,
    by_keys: bool,
    space: Option<(Space, f32)>,
    below: f32,
    stale: bool,
    thaw: bool,
    waiting: Task<()>,
    restore: Option<f32>,
    scrolled: f32,
    failed: bool,
    asking: bool,
    _doubt: Task<()>,
    _tick: Task<()>,
    _typed: Subscription,
}

fn same(one: &Told, other: &Told) -> bool {
    let equal = |(one, other): (&Option<Arc<Paged<Watched>>>, &Option<Arc<Paged<Watched>>>)| match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        (None, None) => true,
        _ => false,
    };
    one.len() == other.len() && one.iter().zip(other).all(equal)
}

impl History {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = match place {
            Place::History(place) => place.text.clone(),
            _ => String::new(),
        };
        let kept = text.clone();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Find in your history").default_value(kept));
        let typed = cx.subscribe_in(&query, window, |page, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                page.typed(window, cx);
            }
        });
        let tick = cx.spawn(async move |page, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let alive = page.update(cx, |page: &mut Self, cx| {
                    page.stale = true;
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        });
        let doubt = cx.spawn(async move |page, cx| {
            let mut wait = DOUBT;
            loop {
                cx.background_executor().timer(wait).await;
                if !page.update(cx, |page: &mut Self, cx| page.ask_itself(cx)).unwrap_or(false) {
                    return;
                }
                wait = ASK_AGAIN;
            }
        });
        views::used(View::History, cx);
        let pages = spot.note("pages", cx).parse::<usize>().unwrap_or(1).clamp(1, MOST_PAGES);
        Self {
            spot,
            focus: cx.focus_handle().tab_stop(true),
            text,
            pages: (1..=pages as i64).map(|page| watch(HistoryPage(page, PER_PAGE), cx)).collect(),
            told: Vec::new(),
            list: watch(WholeLibrary, cx),
            finder: None,
            query,
            typing: Task::ready(()),
            time: cx.new(Time::new),
            all: Vec::new(),
            roll: Roll::default(),
            tuck: Tuck::default(),
            moves: Moves::default(),
            open: lay::read_open(&spot.note("open", cx)),
            at: None,
            by_keys: false,
            space: None,
            below: 0.,
            stale: true,
            thaw: true,
            waiting: Task::ready(()),
            restore: Some(spot.scroll(cx).offset).filter(|offset| *offset > 0.),
            scrolled: 0.,
            failed: false,
            asking: false,
            _doubt: doubt,
            _tick: tick,
            _typed: typed,
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        (self.stale, self.thaw) = (true, true);
        cx.notify();
    }

    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.query.read(cx).value().trim().to_string();
        if text == self.text {
            return;
        }
        self.text = text;
        self.roll.see(0.);
        (self.at, self.restore) = (None, None);
        self.rebuild(cx);
        self.typing = cx.spawn_in(window, async move |page, cx| {
            cx.background_executor().timer(TYPED).await;
            page.update_in(cx, |page, window, cx| {
                let (entry, text) = (page.spot.entry, page.text.clone());
                nav::tabs(window, cx, |tabs| {
                    if let Some(entry) = tabs.entry_mut(entry) {
                        entry.place = Place::History(places::History { text, page: 0 });
                    }
                });
            })
            .ok();
        });
    }

    fn write_text(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.read(cx).value().trim() != text {
            let text = text.to_string();
            self.query.update(cx, |query, cx| query.set_value(text, window, cx));
        }
    }

    fn total(&self) -> i64 {
        self.told.first().and_then(|page| page.as_ref()).map_or(0, |page| page.total)
    }

    fn loaded(&self) -> bool {
        self.told.first().is_some_and(Option::is_some)
    }

    fn more_there(&self) -> bool {
        self.told.last().is_some_and(|page| match page {
            Some(page) => page.has_more && self.pages.len() < MOST_PAGES,
            None => true,
        })
    }

    fn want_more(&mut self, cx: &mut Context<Self>) {
        let whole = self.told.last().and_then(|page| page.as_ref()).is_some_and(|page| page.has_more);
        if !whole || self.told.len() != self.pages.len() || self.pages.len() >= MOST_PAGES {
            return;
        }
        let near = self.roll.scrolled() + self.roll.room() * 3. > self.roll.end();
        if near || !self.text.is_empty() {
            self.pages.push(watch(HistoryPage(self.pages.len() as i64 + 1, PER_PAGE), cx));
            let (spot, pages) = (self.spot, self.pages.len().to_string());
            cx.defer(move |cx| spot.keep("pages", &pages, cx));
        }
    }

    fn known(&mut self, cx: &App) -> HashSet<i64> {
        let Some(shows) = self.list.data(cx).filter(|_| !self.text.is_empty()) else { return HashSet::new() };
        if self.finder.as_ref().is_none_or(|(own, _)| !Arc::ptr_eq(own, &shows)) {
            self.finder = Some((shows.clone(), Finder::of(&shows)));
        }
        let Some((_, finder)) = &self.finder else { return HashSet::new() };
        finder.find(&self.text, shows.len()).into_iter().filter_map(|(at, _)| Some(shows.get(at)?.id)).collect()
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.want_more(cx);
        let told: Told = self.pages.iter().map(|page| page.data(cx)).collect();
        let space = (Space::of(window), f32::from(window.rem_size()));
        let resized = self.space != Some(space);
        let moved = std::mem::replace(&mut self.below, below(cx)) != below(cx);
        if !self.stale && !resized && !moved && same(&self.told, &told) {
            return;
        }
        let first = !self.loaded();
        if !same(&self.told, &told) {
            self.told = told;
            let pages: Vec<&[Watched]> = self.told.iter().flatten().map(|page| page.items.as_slice()).collect();
            self.all = lay::without_doubles(&pages);
        }
        if !std::mem::take(&mut self.thaw) && !resized && !moved && !first && layers::any(window, cx) {
            self.look_again(window, cx);
            return;
        }
        self.space = Some(space);
        self.stale = false;
        let (old, seen) = (self.places(), self.roll.scrolled());
        self.lay_out(roll::unit(window), cx);
        if resized || cx.reduce_motion() || window.last_input_was_keyboard() {
            self.moves.stop();
        } else {
            self.moves.start(&old, &self.places(), self.roll.scrolled() - seen);
        }
        if self.loaded()
            && let Some(offset) = self.restore.take()
        {
            self.roll.see(offset);
        }
    }

    fn places(&self) -> Places {
        self.roll.lines.iter().enumerate().map(|(at, line)| (line.key(), self.roll.top(at))).collect()
    }

    fn lay_out(&mut self, unit: f32, cx: &App) {
        let known = self.known(cx);
        let entries = lay::matching(&self.all, &self.text, &known);
        let mut lines = lay::lay(&entries, &self.open, &views::clock());
        if self.loaded() && self.more_there() {
            lines.push(Line::More);
        } else if !lines.is_empty() {
            lines.push(Line::End);
        }
        let room = |line: &Line| if matches!(line, Line::End) { self.below } else { 0. };
        let heights: Vec<f32> = lines.iter().map(|line| line.tall() + room(line)).collect();
        self.roll.fill(lines, &heights, unit);
        if self.at.as_ref().is_some_and(|at| self.place_of(at).is_none()) {
            self.at = None;
        }
    }

    fn look_again(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.waiting = cx.spawn_in(window, async move |page, cx| {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let done = page.update_in(cx, |page, window, cx| {
                    let free = !layers::any(window, cx);
                    if free {
                        page.stale = true;
                        cx.notify();
                    }
                    free
                });
                if done.unwrap_or(true) {
                    return;
                }
            }
        });
    }

    fn place_of(&self, stop: &Stop) -> Option<usize> {
        self.roll.lines.iter().position(|line| line.stop().as_ref() == Some(stop))
    }

    fn beside(&self) -> bool {
        self.space.is_some_and(|(space, _)| matches!(space.class, Class::L | Class::XL))
    }

    fn width(&self) -> f32 {
        let content = self.space.map_or(800., |(space, _)| space.content);
        if self.beside() { content - BESIDE - BETWEEN } else { content }
    }

    fn turn_open(&mut self, key: &Key, cx: &mut Context<Self>) {
        if !self.open.remove(key) {
            self.open.insert(key.clone());
        }
        let (spot, text) = (self.spot, lay::write_open(&self.open));
        cx.defer(move |cx| spot.keep("open", &text, cx));
        self.rebuild(cx);
    }

    fn ask_itself(&mut self, cx: &mut Context<Self>) -> bool {
        if self.loaded() {
            return false;
        }
        if std::mem::replace(&mut self.asking, true) {
            return true;
        }
        let page = cx.weak_entity();
        let tell = move |failed: bool, cx: &mut App| {
            let _ = page.update(cx, |page, cx| {
                (page.failed, page.asking) = (failed, false);
                cx.notify();
            });
        };
        let fine = tell.clone();
        Change::new(|yoru| yoru.history(1, 1))
            .then(move |_, cx| {
                fine(false, cx);
                store::try_again(cx);
            })
            .otherwise(move |_, cx| tell(true, cx))
            .send(cx);
        true
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        self.failed = false;
        self.ask_itself(cx);
        self.pages.iter().for_each(|page| page.again(cx));
        self.time.update(cx, |time, cx| time.again(cx));
        cx.notify();
    }

    fn not_refreshed(&self, cx: &App) -> Option<bool> {
        self.pages.iter().find_map(|page| match page.look(cx) {
            Look::Old(_, Why::Away) => Some(true),
            Look::Old(_, Why::Failed(_)) => Some(false),
            _ => None,
        })
    }

    fn tell_scroll(&mut self, cx: &mut Context<Self>) {
        let seen = self.roll.scrolled().max(0.);
        let last = (self.roll.end() - self.roll.room()).max(0.);
        let folds = on_phone() && self.loaded() && !self.beside();
        self.tuck = if folds { self.tuck.follow(seen, last) } else { Tuck::open(seen) };
        if self.restore.is_none() && self.loaded() && (self.scrolled - seen).abs() > 0.5 {
            self.scrolled = seen;
            let spot = self.spot;
            cx.defer(move |cx| spot.scrolled_to(Scroll { row: 0, offset: seen }, cx));
        }
    }
}

impl Focusable for History {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for History {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.roll.glide.clone()]
    }

    fn changed(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let Place::History(place) = place else { return };
        if place.text != self.text {
            self.text = place.text.clone();
            self.write_text(&place.text, window, cx);
            self.rebuild(cx);
        }
    }

    fn shown_again(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        views::used(View::History, cx);
        self.changed(place, window, cx);
        self.rebuild(cx);
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.try_again(cx);
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.roll.to_top(cx.entity_id(), window, cx)
    }
}
