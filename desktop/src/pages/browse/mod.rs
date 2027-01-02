mod deck;
mod faces;
mod feed;
mod going;
mod ground;
pub(super) mod plan;
mod recent;
mod tools;

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Context, Entity, FocusHandle, Focusable, Global, KeyDownEvent, Role, ScrollHandle,
    SharedString, Subscription, Task, WeakEntity, Window, canvas, div, point, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::live_region::LiveRegion;
use gpui_kit::component::scroll::Scrollbar;

use self::feed::{Feed, Tail, View, searching};
use self::going::Going;
use self::ground::Ground;
use self::plan::{ACROSS, Plan, covers};
use super::Page;
use super::library::roll::Tuck;
use super::settings::own;
use crate::frame::glow::glow;
use crate::look::{self, u};
use crate::nav::{self, Spot, Top};
use crate::parts::button::button;
use crate::parts::card::Tone;
use crate::parts::controls::{notice, skeleton};
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::layers;
use crate::parts::settle::{settle, slot};
use crate::parts::shelf::heading;
use crate::parts::{BAR, Space, below, on_phone};
use crate::rules::search::{Filter, PAGE_WAIT, Query, link_in, searches};
use crate::server::browse::Studio;
use crate::state::places::{self, Place};
use crate::state::tabs::Scroll;

const HIDE: &str = "yoru.browse.hide_mine";
const PAGES: &str = "pages";
const SEEN: &str = "seen";
const NEAR: f32 = 8.;
const AFTER: f32 = 72.;
const LOOK_AGAIN: Duration = Duration::from_millis(80);
const SPOKEN_AFTER: Duration = Duration::from_millis(600);
const UNDER_LINE: f32 = 12.;

struct Handed {
    place: Place,
    stops: Option<usize>,
}

impl Global for Handed {}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Laid {
    line_top: f32,
    line_tall: f32,
    grid_top: f32,
}

pub struct Browse {
    spot: Spot,
    query: Query,
    pending: Option<Query>,
    sifted_from: Option<(usize, f32)>,
    feed: Entity<Feed>,
    view: Rc<View>,
    ground: Ground,
    hint: SharedString,
    words: Entity<InputState>,
    typed: String,
    typing: Task<()>,
    closing: Task<()>,
    link: Going,
    linked: String,
    plan: Plan,
    shaped: Option<(Space, String)>,
    laid: Rc<Cell<Laid>>,
    at: usize,
    focus: FocusHandle,
    first_focus: FocusHandle,
    tools_focus: FocusHandle,
    grid_focus: FocusHandle,
    recent_focus: [FocusHandle; 5],
    recent_panel: FocusHandle,
    shut: bool,
    view_at: tools::Place,
    scroll: ScrollHandle,
    glide: Glide,
    restore: Option<f32>,
    told: f32,
    tuck: Tuck,
    top: Option<Top>,
    stops: Option<usize>,
    spoken: SharedString,
    speaking: Task<()>,
    _watching: Vec<Subscription>,
}

fn query_of(place: &Place) -> Query {
    let Place::Browse(it) = place else { return Query::default() };
    Query { wanted: it.wanted.clone(), studio_name: it.studio.clone(), page: it.page }
}

fn place_of(query: &Query) -> Place {
    Place::Browse(places::Browse { wanted: query.wanted.clone(), studio: query.studio_name.clone(), page: query.page })
}

fn written(typed: &str, query: &Query) -> Query {
    if link_in(typed).is_some() { query.clone() } else { query.with_text(typed) }
}

fn pasted(before: &str, now: &str) -> bool {
    now.chars().count() > before.chars().count() + 1 && link_in(now).is_some()
}

fn moved_by(before: Option<(i64, f32)>, plan: &Plan, view: &View) -> f32 {
    let Some((id, top)) = before else { return 0. };
    let at = view.faces.iter().position(|face| face.show.id == id);
    at.and_then(|at| plan.place(at)).map_or(0., |(_, now, _)| now - top)
}

fn page_line(tail: &Tail, view: &View, query: &Query) -> SharedString {
    match tail {
        Tail::Nothing { .. } => format!("No results for {}", query.wanted.text.trim()).into(),
        _ => {
            let note = view.blocks.last().map(|block| block.note.clone()).filter(|note| !note.is_empty());
            let count = view.faces.len();
            let words = if count == 1 { "1 result".to_string() } else { format!("{count} results") };
            format!("{} for {}", note.unwrap_or(words.into()), query.wanted.text.trim()).into()
        }
    }
}

impl Browse {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = query_of(place);
        let handed = cx.try_global::<Handed>().is_some_and(|handed| handed.place == *place);
        let stops = if handed { cx.remove_global::<Handed>().stops } else { None };
        let been = !spot.note(SEEN, cx).is_empty();
        spot.keep(SEEN, "1", cx);
        let pages = spot.note(PAGES, cx).parse().unwrap_or(1);
        let ground = Ground::new(cx);
        let settings = own::install(cx);
        let hides = own::get(HIDE, cx) == "true";
        let words = cx.new(|cx| InputState::new(window, cx).placeholder("Search anime"));
        let typed = query.wanted.text.clone();
        words.update(cx, |words, cx| words.set_value(typed.clone(), window, cx));
        let asked = query.clone();
        let feed = cx.new(|cx| Feed::new(asked, pages, hides, cx));
        let watching = vec![
            cx.observe_in(&feed, window, |page, _, window, cx| page.settle(window, cx)),
            cx.observe(&settings, |page, _, cx| {
                let hides = own::get(HIDE, cx) == "true";
                page.feed.update(cx, |feed, cx| feed.hide_mine(hides, cx));
                cx.notify();
            }),
            cx.subscribe_in(&words, window, |page, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => page.typing(window, cx),
                InputEvent::PressEnter { .. } => page.enter(window, cx),
                InputEvent::Blur => page.left_field(window, cx),
                InputEvent::Focus => cx.notify(),
            }),
            cx.observe_in(&nav::yoru(cx), window, |page, _, window, cx| page.rest(window, cx)),
        ];
        let focus = cx.focus_handle();
        let tools_focus = cx.focus_handle();
        let first_focus = match (handed, been) {
            (true, _) => tools_focus.clone(),
            (_, true) => focus.clone(),
            _ if on_phone() => focus.clone(),
            _ => words.read(cx).presentation().focus_handle().clone(),
        };
        let scroll = ScrollHandle::new();
        let restore = Some(spot.scroll(cx).offset).filter(|offset| *offset > 0.);
        if !handed && !been {
            recent::keep(&typed, cx);
        }
        let mut page = Self {
            spot,
            query,
            pending: None,
            sifted_from: None,
            view: feed.read(cx).view(),
            feed,
            ground,
            hint: SharedString::default(),
            words,
            typed,
            typing: Task::ready(()),
            closing: Task::ready(()),
            link: Going::Idle,
            linked: String::new(),
            plan: Plan::default(),
            shaped: None,
            laid: Rc::default(),
            at: 0,
            focus,
            first_focus,
            tools_focus,
            grid_focus: cx.focus_handle().tab_stop(true),
            recent_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            recent_panel: cx.focus_handle(),
            shut: !handed && !been,
            view_at: Rc::default(),
            glide: Glide::new(scroll.clone(), Axis::Vertical),
            scroll,
            restore,
            told: 0.,
            tuck: Tuck::default(),
            top: None,
            stops,
            spoken: SharedString::default(),
            speaking: Task::ready(()),
            _watching: watching,
        };
        page.settle(window, cx);
        page
    }

    fn query_now(&self) -> &Query {
        self.pending.as_ref().unwrap_or(&self.query)
    }

    fn is_here(&self, window: &Window, cx: &App) -> bool {
        let yoru = nav::yoru(cx);
        let yoru = yoru.read(cx);
        yoru.tabs(yoru.window_of(window)).entry().id == self.spot.entry
    }

    fn rest(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let here = self.is_here(window, cx);
        self.ground.hold(!here, cx);
        if !here {
            self.feed.update(cx, |feed, cx| feed.seen(0..1, false, cx));
        }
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

    fn anchor(&self, window: &Window) -> Option<(i64, f32)> {
        let grid = self.laid.get().grid_top;
        let seen = self.seen(window) + BAR + self.laid.get().line_tall;
        if seen <= grid || self.restore.is_some() {
            return None;
        }
        let at = self.plan.first_below(seen - grid)?;
        Some((self.view.faces.get(at)?.show.id, self.plan.place(at)?.1))
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let anchor = self.anchor(window);
        let kept = self.view.faces.get(self.at).map(|face| face.show.id);
        let view = self.feed.read(cx).view();
        let same_list = !self.view.faded || view.faded;
        self.view = view;
        self.shape(window, cx);
        if same_list {
            let by = moved_by(anchor, &self.plan, &self.view);
            if by != 0. {
                self.see(self.seen(window) + by, window);
            }
        }
        let faces = &self.view.faces;
        let again = kept.and_then(|id| faces.iter().position(|face| face.show.id == id));
        self.at = again.unwrap_or(self.at).min(faces.len().saturating_sub(1));
        if faces.is_empty() && self.grid_focus.is_focused(window) {
            self.tools_focus.focus(window, cx);
        }
        self.speak(cx);
        cx.notify();
    }

    fn speak(&mut self, cx: &mut Context<Self>) {
        let unsure = self.view.faded || matches!(self.view.tail, Tail::Loading(_) | Tail::Failed(_));
        if unsure || !searching(self.query_now()) {
            return;
        }
        let words = page_line(&self.view.tail, &self.view, self.query_now());
        if words == self.spoken {
            return;
        }
        self.speaking = cx.spawn(async move |page, cx| {
            cx.background_executor().timer(SPOKEN_AFTER).await;
            let _ = page.update(cx, |page, cx| {
                page.spoken = words;
                cx.notify();
            });
        });
    }

    fn shape(&mut self, window: &Window, cx: &App) {
        let (space, size) = (Space::of(window), own::get(own::COVERS, cx));
        let (columns, width) = covers(space, &size);
        self.plan = Plan::of(&self.view.blocks, columns, width);
        self.shaped = Some((space, size));
    }

    fn reshape(&mut self, window: &Window, cx: &App) {
        let now = (Space::of(window), own::get(own::COVERS, cx));
        if self.shaped.as_ref() == Some(&now) {
            return;
        }
        let anchor = self.anchor(window);
        self.shape(window, cx);
        let by = moved_by(anchor, &self.plan, &self.view);
        if by != 0. {
            self.see(self.seen(window) + by, window);
        }
    }

    fn write_field(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.typed == text {
            return;
        }
        self.typed = text.to_string();
        let text = text.to_string();
        self.words.update(cx, |words, cx| words.set_value(text, window, cx));
    }

    fn typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.words.read(cx).value().to_string();
        let before = std::mem::replace(&mut self.typed, typed.clone());
        if before == typed {
            return;
        }
        self.link = Going::Idle;
        self.shut = false;
        cx.notify();
        if pasted(&before, &typed) {
            self.typing = Task::ready(());
            return self.follow(&typed, window, cx);
        }
        if typed.trim().is_empty() {
            return self.search_now(window, cx);
        }
        self.typing = cx.spawn_in(window, async move |page, cx| {
            cx.background_executor().timer(PAGE_WAIT).await;
            page.update_in(cx, |page, window, cx| page.search_now(window, cx)).ok();
        });
    }

    fn search_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        let query = written(&self.typed, self.query_now());
        if query == *self.query_now() {
            return;
        }
        if self.pending.is_some() {
            self.pending = Some(query);
            self.show(1, cx);
            return self.write(window, cx);
        }
        self.query = query;
        self.show(1, cx);
        if self.seen(window) > NEAR {
            self.see(0., window);
        }
        if self.is_here(window, cx) {
            nav::change(place_of(&self.query), window, cx);
        }
    }

    fn search_for(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.write_field(text, window, cx);
        self.search_now(window, cx);
        recent::keep(text, cx);
        self.words.update(cx, |words, cx| words.focus(window, cx));
        cx.notify();
    }

    fn show(&mut self, pages: usize, cx: &mut Context<Self>) {
        let query = self.query_now().clone();
        self.feed.update(cx, |feed, cx| feed.turn(query, pages, cx));
        cx.notify();
    }

    fn go(&mut self, query: Query, stops: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.typing = Task::ready(());
        let query = written(&self.typed, &query);
        let place = place_of(&query);
        if query == self.query && self.pending.is_none() {
            return;
        }
        if !self.is_here(window, cx) {
            return;
        }
        let stops = stops.filter(|_| window.last_input_was_keyboard());
        cx.set_global(Handed { place: place.clone(), stops });
        nav::change(place, window, cx);
    }

    fn filter(&mut self, filter: Filter, values: &[SharedString], window: &mut Window, cx: &mut Context<Self>) {
        let studios: Vec<Studio> = self.ground.studios(cx).0;
        let query = ground::with(self.query_now(), filter, values, &studios);
        self.sift(query, window, cx);
    }

    fn sift(&mut self, query: Query, window: &mut Window, cx: &mut Context<Self>) {
        let stops = tools::stop_of_filters(Space::of(window).narrow());
        if !layers::any(window, cx) {
            return self.go(query, stops, window, cx);
        }
        if self.pending.replace(query).is_none() {
            self.sifted_from = Some((self.feed.read(cx).pages().max(1), self.restore.unwrap_or(self.seen(window))));
            self.restore = None;
            self.see(0., window);
        }
        self.stops = stops;
        self.show(1, cx);
        self.closing = cx.spawn_in(window, async move |page, cx| {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let open = page.update_in(cx, |page, window, cx| {
                    let open = layers::any(window, cx) && page.is_here(window, cx);
                    if !open {
                        page.write(window, cx);
                    }
                    open
                });
                if !open.unwrap_or(false) {
                    return;
                }
            }
        });
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(query) = self.pending.take() else { return };
        let stops = self.stops.take();
        self.go(query, stops, window, cx);
        let (pages, place) = self.sifted_from.take().unwrap_or((1, 0.));
        self.restore = Some(place);
        self.show(pages, cx);
    }

    fn sort(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        let value = if value == "popular" && !searching(self.query_now()) { "" } else { value };
        let query = self.query_now().with_sort(value);
        let stops = tools::stop_of_sort(Space::of(window).narrow());
        self.go(query, Some(stops), window, cx);
    }

    fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query_now().without_filters();
        self.sift(query, window, cx);
    }

    fn follow_address(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let query = query_of(place);
        if query == self.query && self.pending.is_none() {
            if *self.feed.read(cx).query() != query {
                self.show(1, cx);
            }
            return;
        }
        let text = query.wanted.text.clone();
        self.pending = None;
        self.query = query;
        self.typing = Task::ready(());
        self.write_field(&text, window, cx);
        recent::keep(&text, cx);
        let pages = self.spot.note(PAGES, cx).parse().unwrap_or(1);
        self.restore = Some(self.spot.scroll(cx).offset);
        self.show(pages, cx);
    }

    fn take_over_focus(&mut self, window: &mut Window) {
        let Some(stops) = self.stops.take().filter(|_| self.pending.is_none()) else { return };
        let focus = self.tools_focus.clone();
        window.on_next_frame(move |window, cx| {
            if focus.is_focused(window) {
                for _ in 0..stops {
                    window.focus_next(cx);
                }
            }
        });
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !self.grid_focus.is_focused(window) || self.view.faces.is_empty() {
            return;
        }
        let page = ((Space::of(window).height - BAR) / self.plan.row()).floor() as isize;
        if !press.modifiers.modified()
            && let Some(step) = plan::step(&press.key, page)
        {
            cx.stop_propagation();
            let top = |at: usize| self.plan.place(at).map(|(_, top, _)| top);
            if press.key == "up" && top(self.at) == top(0) {
                self.glide_to(0., window, cx);
                return self.focus_field(window, cx);
            }
            self.at = self.plan.step(self.at, step);
            self.bring(window, cx);
            return cx.notify();
        }
        let view = self.view.clone();
        let searched = self.searched();
        if view.faces.get(self.at).is_some_and(|face| face.key(&searched, press, window, cx)) {
            cx.stop_propagation();
        }
    }

    fn page_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let typing = self.words.read(cx).presentation().focus_handle().is_focused(window);
        if event.keystroke.modifiers.modified() || (typing && event.keystroke.key != "pagedown") {
            return;
        }
        let space = Space::of(window);
        let (page, seen) = ((space.height - BAR) * 0.85, self.seen(window));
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

    fn bring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, top, tall)) = self.plan.place(self.at) else { return };
        let (laid, space, seen) = (self.laid.get(), Space::of(window), self.seen(window));
        let top = laid.grid_top + top;
        let above = top - BAR - laid.line_tall - UNDER_LINE;
        let below = top + tall + 16. + below(cx) - space.height;
        if seen > above {
            self.glide_to(above, window, cx);
        } else if seen < below {
            self.glide_to(below.min(above), window, cx);
        }
    }

    fn searched(&self) -> SharedString {
        let query = self.query_now();
        if searches(&query.wanted.text) { query.wanted.text.clone().into() } else { SharedString::default() }
    }

    fn tell_frame(&mut self, seen: f32, cx: &mut Context<Self>) {
        let (spot, top) = (self.spot, Top { stage: false, scrolled: seen > NEAR });
        if self.top.replace(top) != Some(top) {
            cx.defer(move |cx| spot.top(top, cx));
        }
        if self.pending.is_some() || self.restore.is_some() || (self.told - seen).abs() <= 0.5 {
            return;
        }
        self.told = seen;
        let pages = self.feed.read(cx).pages();
        cx.defer(move |cx| {
            spot.scrolled_to(Scroll { row: 0, offset: seen }, cx);
            spot.keep(PAGES, &if pages > 1 { pages.to_string() } else { String::new() }, cx);
        });
    }

    fn put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(place) = self.restore else { return };
        let laid = self.laid.get();
        if laid.grid_top == 0. {
            return;
        }
        let end = laid.grid_top + self.plan.height + AFTER + below(cx);
        let waits = matches!(self.view.tail, Tail::Loading(_)) || (self.view.can_grow && !self.view.faces.is_empty());
        if place + Space::of(window).height <= end || !waits {
            self.see(place, window);
            self.restore = None;
        } else if self.view.can_grow {
            self.grow(cx);
        }
    }

    fn grow(&self, cx: &mut Context<Self>) {
        let feed = self.feed.downgrade();
        cx.defer(move |cx| {
            feed.update(cx, |feed, cx| feed.more(cx)).ok();
        });
    }

    fn near(&self, drawn: &Range<usize>, cx: &mut Context<Self>) {
        let pages = drawn.clone().filter_map(|at| self.view.faces.get(at)).map(|face| face.page);
        let (least, most) = pages.fold((usize::MAX, 0), |(least, most), page| (least.min(page), most.max(page)));
        let near = if least == usize::MAX { 0..1 } else { least..most + 1 };
        let feed = self.feed.downgrade();
        cx.defer(move |cx| {
            feed.update(cx, |feed, cx| feed.seen(near, true, cx)).ok();
        });
    }

    fn grid(&self, drawn: Range<usize>, space: Space, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let (plan, view) = (&self.plan, self.view.clone());
        let focused = self.grid_focus.is_focused(window);
        let searched = self.searched();
        let mut first = 0;
        let alerts: Vec<(usize, bool)> = view
            .blocks
            .iter()
            .map(|block| {
                first += block.count;
                (first, block.alerts)
            })
            .collect();
        let heads: Vec<AnyElement> = plan
            .heads
            .iter()
            .map(|(at, top)| {
                let block = &view.blocks[*at];
                let head = heading(block.title.clone(), block.note.clone(), cx);
                div().absolute().left_0().right_0().top(u(*top)).child(head).into_any_element()
            })
            .collect();
        let cards: Vec<AnyElement> = drawn
            .filter_map(|at| {
                let face = view.faces.get(at)?;
                let (left, top, _) = plan.place(at)?;
                let alert = alerts.iter().find(|(end, _)| at < *end).is_some_and(|(_, alert)| *alert);
                let card = face.draw(plan.width, focused && at == self.at, alert, &searched, cx);
                Some(div().absolute().left(u(left)).top(u(top)).child(card).into_any_element())
            })
            .collect();
        div()
            .id("results")
            .role(Role::List)
            .aria_label("Results")
            .test_support()
            .track_focus(&self.grid_focus)
            .on_key_down(cx.listener(Self::key))
            .relative()
            .w(u(space.content))
            .h(u(plan.height))
            .when(view.faded, |grid| grid.opacity(0.5))
            .children(heads)
            .children(cards)
            .into_any_element()
    }

    fn tail(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let grey = |lines: f32| {
            let rows = (lines / self.plan.row()).ceil().max(1.) as usize;
            skeleton("grey").covers(self.plan.width, self.plan.columns * rows)
        };
        let gap = if self.view.faces.is_empty() { 0. } else { ACROSS + 8. };
        Some(match self.view.tail.clone() {
            Tail::End => return None,
            Tail::Loading(title) => {
                let rows = grey(Space::of(window).height - 260.);
                let title = (!title.is_empty()).then(|| heading(title, SharedString::default(), cx).mb(u(8.)));
                let above = if self.view.faces.is_empty() { 0. } else { 28. };
                div().pt(u(above)).children(title).child(rows).into_any_element()
            }
            Tail::More => div().pt(u(gap)).child(grey(1.).one_line()).into_any_element(),
            Tail::AskMore => div()
                .pt(u(gap))
                .child(button("load-more", "Look for more").on_click(cx.listener(|page, _, _, cx| page.grow(cx))))
                .into_any_element(),
            Tail::MoreFailed => {
                let again = cx.listener(|page, _, _, cx| page.try_again(cx));
                let told = notice("more-failed", Tone::Wait, "Couldn't load more.")
                    .button(button("more-again", "Try again").on_click(again));
                div().pt(u(gap)).child(told).into_any_element()
            }
            Tail::Failed(words) => {
                let again = cx.listener(|page, _, _, cx| page.try_again(cx));
                let title = if words == feed::AWAY { "Yoru isn't answering." } else { "Couldn't load this" };
                let line = if words == feed::AWAY { "This list comes back as soon as it does.".into() } else { words };
                empty("cloud-off", title)
                    .line(line)
                    .button(button("try-again", "Try again").main().on_click(again))
                    .into_any_element()
            }
            Tail::Nothing { title, hint, can_clear, later_page } => {
                let mut told = empty("search", title);
                if !hint.is_empty() {
                    told = told.line(hint);
                }
                for chip in if can_clear { self.chips(cx) } else { Vec::new() } {
                    told = told.button(chip);
                }
                if can_clear {
                    let clear = cx.listener(|page, _, window, cx| page.clear_filters(window, cx));
                    told = told.button(button("nothing-clear", "Clear filters").on_click(clear));
                }
                if later_page {
                    let start = cx.listener(|page, _, window, cx| {
                        let query = page.query_now().on_page(0);
                        page.go(query, Some(1), window, cx);
                    });
                    told = told.button(button("nothing-start", "Show from the start").on_click(start));
                }
                told.into_any_element()
            }
        })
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
                if far(before.line_top, now.line_top)
                    || far(before.line_tall, now.line_tall)
                    || far(before.grid_top, now.grid_top)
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
}

impl Focusable for Browse {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.first_focus.clone()
    }
}

impl Page for Browse {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.glide.clone()]
    }

    fn changed(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_address(place, window, cx);
    }

    fn shown_again(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_address(place, window, cx);
        self.rest(window, cx);
        self.shut = true;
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

impl Render for Browse {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.reshape(window, cx);
        self.ground.learn(cx);
        self.put_back(window, cx);
        self.take_over_focus(window);
        let hint = self.ground.hint(cx);
        if self.hint != hint {
            self.hint = hint.clone();
            self.words.update(cx, |words, cx| words.set_placeholder(hint, window, cx));
        }
        let (look, space, view) = (look::of(cx).clone(), Space::of(window), self.view.clone());
        let (seen, laid) = (self.seen(window).max(0.), self.laid.get());
        self.tell_frame(seen, cx);
        let from = seen - laid.grid_top;
        let drawn = self.plan.seen(from - self.plan.row(), from + space.height + 3. * self.plan.row());
        self.near(&drawn, cx);
        let grown = laid.grid_top + self.plan.height;
        if view.can_grow && view.tail == Tail::More && self.restore.is_none() && seen + 3. * space.height > grown {
            self.grow(cx);
        }
        let page = cx.weak_entity();
        self.tuck = if on_phone() { self.tuck.follow(seen, f32::MAX) } else { Tuck::open(seen) };
        let stuck = laid.line_tall > 0. && laid.line_top < seen + BAR && seen > 0. && !self.tuck.on;
        let line = div()
            .tab_group()
            .tab_index(1)
            .w_full()
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .child(self.filter_line(&view, space, cx));
        let holder = div().relative().w_full().child(self.measure(
            |laid, top, tall| {
                laid.line_top = top;
                laid.line_tall = tall;
            },
            page.clone(),
        ));
        let (holder, over) = if stuck {
            let under = div().absolute().left_0().top(u(seen + BAR)).w_full().bg(look.page).border_b_1();
            let under = under.border_color(look.line).child(glow(&look, 1.)).child(line.relative());
            let over = under.block_mouse_except_scroll();
            (holder.h(u(laid.line_tall)), Some(over))
        } else {
            (holder.child(line), None)
        };
        let top_line = self.top_line(window, cx);
        let troubles = self.troubles(cx);
        let count = if tools::count_fits(space) { None } else { self.count(&view, cx) };
        let notes = self.notes(&view, cx);
        let start = div()
            .tab_group()
            .tab_index(0)
            .w_full()
            .pt(u(BAR + 12.))
            .pb(u(4.))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .flex()
            .flex_col()
            .child(top_line)
            .child(slot("troubles", (!troubles.is_empty()).then(|| div().pt(u(8.)).children(troubles))));
        let body = div()
            .tab_group()
            .tab_index(2)
            .w_full()
            .pt(u(UNDER_LINE))
            .pb(u(AFTER + below(cx)))
            .pl(u(space.left()))
            .pr(u(space.class.side()))
            .flex()
            .flex_col()
            .when(count.is_some() || space.narrow(), |body| {
                let line = div().pb(u(8.)).flex().items_center().gap(u(8.));
                let line = line.child(div().flex_1().min_w_0().children(count));
                body.child(line.children(space.narrow().then(|| self.surprise_button(cx))))
            })
            .child(
                settle("notes", notes.len() as u64, {
                    let some = !notes.is_empty();
                    div().when(some, |all| all.pb(u(16.)).flex().flex_col().gap(u(8.)).children(notes))
                })
                .by_itself(),
            )
            .child(div().relative().w_full().child(self.measure(|laid, top, _| laid.grid_top = top, page)))
            .when(!view.faces.is_empty(), |body| body.child(self.grid(drawn, space, window, cx)))
            .children(self.tail(window, cx));
        div()
            .id("browse")
            .tab_group()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::page_key))
            .relative()
            .size_full()
            .child(
                div()
                    .id("browse-scroll")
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
            .child(Scrollbar::vertical(&self.scroll))
            .child(LiveRegion::new("browse-spoken", self.spoken.clone()))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Show;
    use crate::server::browse::Wanted;

    #[test]
    fn the_address_carries_words_filters_studio_and_page() {
        let query = Query {
            wanted: Wanted { text: "magic".into(), genres: vec!["Action".into()], studio: 569, ..Wanted::default() },
            studio_name: "MAPPA".into(),
            page: 3,
        };
        assert_eq!(query_of(&place_of(&query)), query);
        assert_eq!(Place::read(&place_of(&query).address()).as_ref().map(query_of), Some(query));
        assert_eq!(query_of(&Place::Home), Query::default());
    }

    #[test]
    fn a_link_never_becomes_a_search() {
        let query = Query::default().with_text("magic");
        assert_eq!(written("https://anilist.co/anime/1", &query), query);
        assert_eq!(written("m", &query).wanted.text, "");
        assert_eq!(written("magi", &query).wanted.text, "magi");
    }

    #[test]
    fn only_a_pasted_link_opens_by_itself() {
        let link = "https://anilist.co/anime/154587";
        assert!(pasted("", link));
        assert!(!pasted("https://anilist.co/anime/15458", link));
        assert!(!pasted("", "a long title pasted here"));
    }

    fn view(ids: &[i64]) -> View {
        let face = |id: &i64| faces::Face {
            show: Show { id: *id, ..Show::default() },
            line: SharedString::default(),
            air: false,
            score: None,
            badge: None,
            play: None,
            page: 0,
        };
        let blocks = vec![plan::Block { count: ids.len(), ..plan::Block::default() }];
        View { faces: ids.iter().map(face).collect(), blocks, ..View::default() }
    }

    #[test]
    fn the_same_cover_stays_where_it_was() {
        let ids: Vec<i64> = (1..=40).collect();
        let all = view(&ids);
        let (wide, slim) = (Plan::of(&all.blocks, 4, 100.), Plan::of(&all.blocks, 2, 100.));
        let anchor = Some((9, wide.place(8).unwrap().1));
        assert_eq!(moved_by(anchor, &slim, &all), slim.place(8).unwrap().1 - wide.place(8).unwrap().1);
        assert_eq!(moved_by(Some((99, 5.)), &slim, &all), 0.);
        assert_eq!(moved_by(None, &slim, &all), 0.);
    }

    #[test]
    fn what_is_said_aloud_has_the_count_and_the_words() {
        let query = Query::default().with_text("magic");
        assert_eq!(page_line(&Tail::End, &view(&[1]), &query), "1 result for magic");
        assert_eq!(page_line(&Tail::End, &view(&[1, 2]), &query), "2 results for magic");
        let nothing = Tail::Nothing { title: "".into(), hint: "", can_clear: false, later_page: false };
        assert_eq!(page_line(&nothing, &View::default(), &query), "No results for magic");
    }
}
