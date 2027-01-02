mod cards;
mod columns;
mod draw;
mod facts;
mod files;
mod keys;
mod line;
mod menus;
mod moves;
mod pull;
pub mod roll;
mod sift;
mod table;
pub mod views;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, Global, SharedString, Subscription, Task, Window};
use gpui_kit::component::input::{InputEvent, InputState};

use self::columns::{Col, Columns};
use self::facts::{Extra, Extras, InOrder};
use self::moves::Stop;
use self::pull::Pull;
use self::roll::{Roll, Tuck};
use self::sift::{Line, Sift};
use self::views::View;
use super::Page;
use super::settings::own;
use crate::actions::{Picked, Show};
use crate::nav::{self, Spot};
use crate::parts::card::{cover_height, season_height};
use crate::parts::glide::Glide;
use crate::parts::moves::{Moves, Places};
use crate::parts::{Space, below, layers, on_phone};
use crate::rules::finding::{Finder, Fit};
use crate::rules::library::{in_sections, season_of};
use crate::server::library::{Counts, Shelf, Shelved};
use crate::server::shows::ListStatus;
use crate::state::fetching::{AccountList, FilterChoices, PrefsOf, WholeLibrary};
use crate::state::places::{self, Place};
use crate::state::store::{self, Change, Look, Watch, Why, watch};
use crate::state::tabs::Scroll;

#[allow(unused_imports)]
pub use self::views::last_used;

const LAYOUT: &str = "yoru.library.layout";
const COLUMNS: &str = "yoru.library.columns";
const FOLDS: &str = "yoru.library.folds";
const LOOK_AGAIN: Duration = Duration::from_millis(400);
const TICK: Duration = Duration::from_secs(60);
const DOUBT: Duration = Duration::from_secs(3);
const ASK_AGAIN: Duration = Duration::from_secs(10);
const TYPED: Duration = Duration::from_millis(400);
const HOLDS: Duration = Duration::from_secs(4);
const COMES: Duration = Duration::from_millis(180);
const DIM: f32 = 0.5;
const HEADING: f32 = 52.;
const ROW: f32 = 58.;
const ACROSS: f32 = 16.;
const DOWN: f32 = 24.;
const LAST: f32 = 32.;
const RIM: f32 = 6.;
const PICKING: f32 = 84.;

#[derive(Default)]
struct Carry {
    place: places::Library,
    picked: Picked<i64>,
    order: Option<Arc<Vec<i64>>>,
}

#[derive(Default)]
struct Carried(Option<Carry>);

impl Global for Carried {}

#[derive(Clone, Default)]
struct Told {
    list: Option<Arc<Vec<Shelved>>>,
    order: Option<Arc<Vec<i64>>>,
    waits: bool,
    extras: Option<Arc<HashMap<i64, Extra>>>,
}

fn same<T>(one: &Option<Arc<T>>, other: &Option<Arc<T>>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => Arc::ptr_eq(one, other),
        (None, None) => true,
        _ => false,
    }
}

impl Told {
    fn same(&self, other: &Self) -> bool {
        same(&self.list, &other.list)
            && same(&self.order, &other.order)
            && same(&self.extras, &other.extras)
            && self.waits == other.waits
    }
}

pub struct Library {
    spot: Spot,
    focus: FocusHandle,
    place: places::Library,
    list: Watch<WholeLibrary>,
    order: Watch<InOrder>,
    extras: Option<Watch<Extras>>,
    choices: Watch<FilterChoices>,
    accounts: Watch<AccountList>,
    prefs: Watch<PrefsOf>,
    told: Told,
    carried: Option<Arc<Vec<i64>>>,
    shows: Arc<Vec<Shelved>>,
    seats: HashMap<i64, usize>,
    seasoned: HashSet<i64>,
    finder: Option<Finder>,
    counts: Counts,
    grid: bool,
    size: String,
    columns: Columns,
    usual_columns: bool,
    folds: BTreeSet<ListStatus>,
    roll: Roll<Line>,
    ids: Vec<i64>,
    lanes: usize,
    wide: f32,
    space: Option<(Space, f32)>,
    below: f32,
    stale: bool,
    reshaped: bool,
    thaw: bool,
    waiting: Task<()>,
    held: Option<HashMap<i64, usize>>,
    holding: Task<()>,
    moves: Moves,
    folded: Option<f32>,
    refit: bool,
    came: Option<Instant>,
    bar: Option<(Vec<Show>, usize)>,
    query: Entity<InputState>,
    typing: Task<()>,
    at: Option<Stop>,
    lane: usize,
    picked: Picked<i64>,
    pull: Option<Pull>,
    restore: Option<f32>,
    scrolled: f32,
    tuck: Tuck,
    sizing: Option<(Col, f32, f32)>,
    spoken: SharedString,
    by_keys: bool,
    failed: bool,
    asking: bool,
    _doubt: Task<()>,
    _tick: Task<()>,
    _heard: [Subscription; 2],
}

impl Library {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let place = match place {
            Place::Library(place) => place.clone(),
            _ => places::Library::default(),
        };
        let kept = own::install(cx);
        let carry = cx.default_global::<Carried>().0.take();
        let carry = carry.filter(|carry| carry.place == place).unwrap_or_default();
        let text = place.shelf.text.clone();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter your list").default_value(text));
        let typed = cx.subscribe_in(&query, window, |page, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Change) {
                page.typed(window, cx);
            }
        });
        let changed = cx.observe(&kept, |page: &mut Self, _, cx| page.read_own(cx));
        let tick = cx.spawn(async move |page, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if page.update(cx, |_: &mut Self, cx| cx.notify()).is_err() {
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
        views::used(View::Mine, cx);
        views::left_list(&place, cx);
        let at = spot.note("at", cx).parse().ok().map(Stop::Show);
        let mut page = Self {
            spot,
            focus: cx.focus_handle().tab_stop(true),
            list: watch(WholeLibrary, cx),
            order: watch(InOrder(sift::for_server(&place.shelf)), cx),
            extras: None,
            choices: watch(FilterChoices, cx),
            accounts: watch(AccountList, cx),
            prefs: watch(PrefsOf(0), cx),
            told: Told::default(),
            carried: carry.order,
            shows: Arc::default(),
            seats: HashMap::new(),
            seasoned: HashSet::new(),
            finder: None,
            counts: Counts::default(),
            grid: true,
            size: String::new(),
            columns: Columns::default(),
            usual_columns: true,
            folds: BTreeSet::new(),
            roll: Roll::default(),
            ids: Vec::new(),
            lanes: 1,
            wide: 152.,
            space: None,
            below: 0.,
            stale: true,
            reshaped: false,
            thaw: true,
            waiting: Task::ready(()),
            held: None,
            holding: Task::ready(()),
            moves: Moves::default(),
            folded: None,
            refit: false,
            came: None,
            bar: None,
            query,
            typing: Task::ready(()),
            at,
            lane: 0,
            picked: carry.picked,
            pull: None,
            restore: Some(spot.scroll(cx).offset).filter(|offset| *offset > 0.),
            scrolled: 0.,
            tuck: Tuck::default(),
            sizing: None,
            spoken: SharedString::default(),
            by_keys: false,
            failed: false,
            asking: false,
            _doubt: doubt,
            _tick: tick,
            _heard: [typed, changed],
            place,
        };
        page.read_own(cx);
        page
    }

    fn read_own(&mut self, cx: &mut Context<Self>) {
        let grid = own::get(LAYOUT, cx) != "list";
        let size = own::get(own::COVERS, cx);
        let text = own::get(COLUMNS, cx);
        self.usual_columns = text.is_empty();
        let columns = Columns::read(&text);
        let folds = sift::read_folds(&own::get(FOLDS, cx));
        if (grid, &size, &columns, &folds) != (self.grid, &self.size, &self.columns, &self.folds) {
            self.reshaped |= (grid, &size) != (self.grid, &self.size);
            (self.grid, self.size, self.columns, self.folds) = (grid, size, columns, folds);
            self.rebuild(cx);
        }
        self.want_extras(cx);
    }

    fn keep_own(&mut self, key: &str, value: &str, cx: &mut Context<Self>) {
        if let Err(why) = own::set(key, value, cx) {
            crate::state::undo::warn(why, None, cx);
        }
        self.read_own(cx);
    }

    fn want_extras(&mut self, cx: &mut Context<Self>) {
        let wanted = sift::needs_extras(&self.place.shelf) || (!self.grid && self.own_columns().needs_extras());
        if wanted && self.extras.is_none() {
            self.extras = Some(watch(Extras, cx));
        } else if !wanted {
            self.extras = None;
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        (self.stale, self.thaw) = (true, true);
        cx.notify();
    }

    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.query.read(cx).value().trim().to_string();
        if text == self.place.shelf.text {
            return;
        }
        self.take(Shelf { text, ..self.place.shelf.clone() }, cx);
        self.typing = cx.spawn_in(window, async move |page, cx| {
            cx.background_executor().timer(TYPED).await;
            page.update_in(cx, |page, window, cx| page.write_place(window, cx)).ok();
        });
    }

    fn write_place(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (entry, place) = (self.spot.entry, Place::Library(self.place.clone()));
        nav::tabs(window, cx, |tabs| {
            if let Some(entry) = tabs.entry_mut(entry) {
                entry.place = place;
            }
        });
    }

    fn take(&mut self, shelf: Shelf, cx: &mut Context<Self>) {
        self.place = places::Library { shelf, page: 0 };
        self.order.turn(InOrder(sift::for_server(&self.place.shelf)), cx);
        self.want_extras(cx);
        self.roll.see(0.);
        (self.restore, self.at, self.lane) = (None, None, 0);
        (self.held, self.refit) = (None, true);
        views::left_list(&self.place, cx);
        self.rebuild(cx);
    }

    fn turn(&mut self, shelf: Shelf, window: &mut Window, cx: &mut Context<Self>) {
        if shelf == self.place.shelf {
            return;
        }
        let place = places::Library { shelf, page: 0 };
        if window.last_input_was_keyboard() || layers::any(window, cx) {
            self.write_text(&place.shelf.text, window, cx);
            self.take(place.shelf, cx);
            return self.write_place(window, cx);
        }
        let carry = Carry {
            place: place.clone(),
            picked: std::mem::take(&mut self.picked),
            order: self.as_seen(sift::read_sort(&place.shelf.sort).1).or_else(|| self.told.order.clone()),
        };
        cx.default_global::<Carried>().0 = Some(carry);
        nav::change(Place::Library(place), window, cx);
    }

    fn write_text(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.query.read(cx).value().trim() != text {
            let text = text.to_string();
            self.query.update(cx, |query, cx| query.set_value(text, window, cx));
        }
    }

    fn known(&self, cx: &App) -> Told {
        let look = self.order.look(cx);
        let waits = matches!(look, Look::Loading | Look::Old(_, Why::Before));
        Told {
            list: self.list.data(cx),
            order: look.data().cloned(),
            waits,
            extras: self.extras.as_ref().and_then(|extras| extras.data(cx)),
        }
    }

    fn still_waits(&self) -> bool {
        self.told.waits && self.told.list.is_some()
    }

    fn unsure(&self) -> bool {
        self.still_waits() && self.told.order.is_none() && self.carried.is_none()
    }

    fn sectioned(&self) -> bool {
        in_sections(&self.place.shelf, self.grid)
    }

    fn room(&self) -> f32 {
        self.space.map_or(800., |(space, _)| space.content)
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let told = self.known(cx);
        let space = (Space::of(window), f32::from(window.rem_size()));
        let resized = self
            .space
            .is_none_or(|(own, rem)| own.class != space.0.class || own.content != space.0.content || rem != space.1);
        let moved = std::mem::replace(&mut self.below, below(cx)) != below(cx);
        if !self.stale && !resized && !moved && self.told.same(&told) {
            return;
        }
        let first = self.told.list.is_none();
        if !same(&self.told.list, &told.list) {
            self.learn(told.list.clone().unwrap_or_default());
        }
        self.refit |= !same(&self.told.order, &told.order);
        self.told = told;
        let frozen = !std::mem::take(&mut self.thaw) && !resized && !moved && !first;
        if frozen && (layers::any(window, cx) || self.pull.is_some()) {
            self.look_again(window, cx);
            return;
        }
        let reshaped = std::mem::take(&mut self.reshaped);
        let anchor = ((resized || reshaped) && !first).then(|| self.anchor()).flatten();
        self.space = Some(space);
        self.stale = false;
        let was = (self.places(), self.ids.clone(), self.folded.unwrap_or_else(|| self.roll.scrolled()));
        self.lay_out(space.0, roll::unit(window));
        if resized || first || cx.reduce_motion() || window.last_input_was_keyboard() {
            self.moves.stop();
            (self.refit, self.folded, self.came) = (false, None, None);
        } else {
            self.move_on(was, reshaped);
        }
        if let Some((id, into)) = anchor {
            self.back_to(id, into);
        }
        if self.told.list.is_some()
            && let Some(offset) = self.restore.take()
        {
            self.roll.see(offset);
        }
    }

    fn move_on(&mut self, (places, ids, seen): (Places, Vec<i64>, f32), reshaped: bool) {
        let (refit, folded) = (std::mem::take(&mut self.refit), self.folded.take().is_some());
        let other = self.ids != ids;
        if folded || !refit && !reshaped && !self.grid {
            let now = self.places();
            return self.moves.start(&places, &now, self.roll.scrolled() - seen);
        }
        if other || reshaped {
            self.moves.stop();
            self.came = (!ids.is_empty()).then(Instant::now);
        }
    }

    fn came(&self) -> f32 {
        let part = self.came.map_or(1., |since| since.elapsed().as_secs_f32() / COMES.as_secs_f32());
        1. - (1. - part.min(1.)).powi(3) * (1. - DIM)
    }

    fn moving(&self) -> bool {
        self.moves.running() || self.came.is_some_and(|since| since.elapsed() < COMES)
    }

    fn key_of(&self, line: &Line) -> String {
        let id = |at: usize| self.ids.get(at).copied().unwrap_or_default();
        match line {
            Line::Head { status, .. } => format!("head {status:?}"),
            Line::Covers { from, .. } => format!("covers {}", id(*from)),
            Line::Row(at) => format!("row {}", id(*at)),
            Line::End => "end".into(),
        }
    }

    fn places(&self) -> Places {
        self.roll.lines.iter().enumerate().map(|(at, line)| (self.key_of(line), self.roll.top(at))).collect()
    }

    fn learn(&mut self, shows: Arc<Vec<Shelved>>) {
        self.seats = shows.iter().enumerate().map(|(at, show)| (show.id, at)).collect();
        let season = |show: &&Shelved| season_of(&show.title, show.format.as_deref()).season.is_some();
        self.seasoned = shows.iter().filter(season).map(|show| show.id).collect();
        self.counts = sift::counts(&shows);
        self.shows = shows;
        self.finder = None;
        let seats = &self.seats;
        let some = !self.picked.keys.is_empty();
        self.picked.keep_only(|id| seats.contains_key(id));
        if some && self.picked.keys.is_empty() {
            self.picked.stop();
        }
    }

    fn look_again(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.waiting = cx.spawn_in(window, async move |page, cx| {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let done = page.update_in(cx, |page, window, cx| {
                    let free = !layers::any(window, cx) && page.pull.is_none();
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

    fn found(&mut self) -> Option<HashSet<usize>> {
        let text = self.place.shelf.text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        let shows = &self.shows;
        let finder = self.finder.get_or_insert_with(|| Finder::of(shows));
        let fits = finder.find(&text, shows.len().max(1));
        let surely = fits.iter().any(|(_, fit)| *fit < Fit::Slip);
        Some(fits.into_iter().filter(|(_, fit)| !surely || *fit < Fit::Slip).map(|(at, _)| at).collect())
    }

    fn rows(&mut self) -> Vec<usize> {
        let found = self.found();
        let shelf = &self.place.shelf;
        let old = self.told.order.as_ref().or(self.carried.as_ref());
        let seen = self.as_seen(sift::read_sort(&shelf.sort).1);
        let order = match self.told.waits {
            true if sift::server_sifts(shelf) => old,
            true => seen.as_ref().or(self.carried.as_ref()),
            false => old,
        };
        let sift = Sift {
            shows: &self.shows,
            order: order.map(|order| order.as_slice()),
            found: found.as_ref(),
            shelf,
            extras: self.told.extras.as_deref(),
        };
        let mut rows = sift.rows();
        if let Some(held) = &self.held {
            rows.sort_by_key(|at| held.get(&self.shows[*at].id).copied().unwrap_or(usize::MAX));
        }
        rows
    }

    fn as_seen(&self, back: bool) -> Option<Arc<Vec<i64>>> {
        sift::as_seen(&self.ids, back).map(Arc::new)
    }

    pub(super) fn hold_order(&mut self, cx: &mut Context<Self>) {
        if self.held.is_none() {
            self.held = Some(self.ids.iter().enumerate().map(|(at, id)| (*id, at)).collect());
        }
        self.holding = cx.spawn(async move |page, cx| {
            cx.background_executor().timer(HOLDS).await;
            page.update(cx, |page, cx| {
                page.held = None;
                page.rebuild(cx);
            })
            .ok();
        });
    }

    fn lay_out(&mut self, space: Space, unit: f32) {
        let rows = self.rows();
        if self.grid {
            self.lanes = space.covers(&self.size, ACROSS);
            self.wide = space.column(self.lanes, ACROSS);
        }
        let folds = self.sectioned().then_some(&self.folds);
        let laid = sift::lay(&rows, &self.shows, self.grid.then_some(self.lanes), folds);
        self.ids = laid.ids;
        let mut heights: Vec<f32> = laid.lines.iter().map(|line| self.tall(line)).collect();
        if let (Some(height), Some(Line::Covers { .. } | Line::Row(_))) = (heights.first_mut(), laid.lines.first()) {
            *height += RIM;
        }
        self.roll.fill(laid.lines, &heights, unit);
        let total = rows.len() as i64;
        self.spoken = if self.narrowed() { crate::rules::library::matches_line(total) } else { String::new() }.into();
        if self.at.is_some_and(|at| moves::place_of(&self.roll.lines, &self.ids, at).is_none()) {
            self.at = None;
        }
    }

    fn tall(&self, line: &Line) -> f32 {
        match line {
            Line::Head { .. } => HEADING,
            Line::Covers { from, to } if self.three_lines(*from, *to) => season_height(self.wide) + DOWN,
            Line::Covers { .. } => cover_height(self.wide) + DOWN,
            Line::Row(_) => ROW,
            Line::End => LAST + self.below + if self.picked.on { PICKING } else { 0. },
        }
    }

    fn lead(&self, at: usize) -> f32 {
        let shows = matches!(self.roll.lines.get(at), Some(Line::Covers { .. } | Line::Row(_)));
        if at == 0 && shows { RIM } else { 0. }
    }

    fn says_status(&self) -> bool {
        !self.sectioned() && self.place.shelf.status.is_none()
    }

    fn three_lines(&self, from: usize, to: usize) -> bool {
        let shown = self.ids.get(from..to).unwrap_or_default();
        self.says_status() || shown.iter().any(|id| self.seasoned.contains(id))
    }

    fn narrowed(&self) -> bool {
        !self.place.shelf.text.is_empty() || crate::rules::library::filter_count(&self.place.shelf) > 0
    }

    fn anchor(&self) -> Option<(i64, f32)> {
        let seen = self.roll.scrolled();
        if seen <= 1. {
            return None;
        }
        let from = self.roll.at(seen)?;
        self.roll.lines[from..].iter().enumerate().find_map(|(more, line)| match line {
            Line::Covers { from: first, .. } | Line::Row(first) => {
                Some((*self.ids.get(*first)?, seen - self.roll.top(from + more)))
            }
            _ => None,
        })
    }

    fn back_to(&self, id: i64, into: f32) {
        if let Some(place) = moves::place_of(&self.roll.lines, &self.ids, Stop::Show(id)) {
            self.roll.see(self.roll.top(place.line) + into.min(0.));
        }
    }

    fn show(&self, id: i64) -> Option<&Shelved> {
        self.shows.get(*self.seats.get(&id)?)
    }

    fn picked_shows(&self) -> Vec<Show> {
        let picked = self.shows.iter().filter(|show| self.picked.has(&show.id));
        picked.map(Show::from).collect()
    }

    fn stop_picking(&mut self, cx: &mut Context<Self>) {
        self.picked.stop();
        self.rebuild(cx);
    }

    fn fold(&mut self, status: ListStatus, cx: &mut Context<Self>) {
        let mut folds = self.folds.clone();
        if !folds.remove(&status) {
            folds.insert(status);
        }
        self.folded = Some(self.roll.scrolled());
        self.keep_own(FOLDS, &sift::write_folds(&folds), cx);
        let head = moves::place_of(&self.roll.lines, &self.ids, Stop::Head(status));
        if let Some(head) = head.filter(|head| self.roll.top(head.line) < self.roll.scrolled()) {
            self.roll.see(self.roll.top(head.line));
        }
    }

    fn not_refreshed(&self, cx: &App) -> Option<bool> {
        match self.list.look(cx) {
            Look::Old(_, Why::Away) => Some(true),
            Look::Old(_, Why::Failed(_)) => Some(false),
            _ => None,
        }
    }

    fn ask_itself(&mut self, cx: &mut Context<Self>) -> bool {
        if self.told.list.is_some() {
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
        Change::new(|yoru| yoru.library_counts())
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
        self.list.again(cx);
        self.order.again(cx);
        self.choices.again(cx);
        if let Some(extras) = &self.extras {
            extras.again(cx);
        }
        cx.notify();
    }

    fn tell_scroll(&mut self, window: &Window, cx: &mut Context<Self>) {
        let seen = self.roll.scrolled().max(0.);
        let last = (self.roll.end() - self.roll.room()).max(0.);
        let low = self.space.is_some_and(|(space, _)| space.low());
        let typing = !on_phone() && self.query.focus_handle(cx).is_focused(window);
        self.tuck = if low && !typing { self.tuck.follow(seen, last) } else { Tuck::open(seen) };
        if self.restore.is_none() && self.told.list.is_some() && (self.scrolled - seen).abs() > 0.5 {
            self.scrolled = seen;
            let spot = self.spot;
            cx.defer(move |cx| spot.scrolled_to(Scroll { row: 0, offset: seen }, cx));
        }
    }
}

impl Focusable for Library {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Library {
    fn rolls(&self) -> Vec<Glide> {
        vec![self.roll.glide.clone()]
    }

    fn changed(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        let Place::Library(place) = place else { return };
        if place.shelf != self.place.shelf {
            self.take(place.shelf.clone(), cx);
            self.write_text(&place.shelf.text, window, cx);
        }
    }

    fn shown_again(&mut self, place: &Place, window: &mut Window, cx: &mut Context<Self>) {
        views::used(View::Mine, cx);
        views::left_list(&self.place, cx);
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
