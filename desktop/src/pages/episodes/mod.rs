#![allow(dead_code)]

mod bar;
mod doing;
mod grid;
mod kept;
mod keys;
mod rows;
mod tools;

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Axis, Bounds, Context, Entity, EntityId, FocusHandle, Focusable, Global, Pixels, Role, ScrollHandle,
    SharedString, Subscription, Task, Window, canvas, div, point, px,
};
use gpui_kit::component::input::{InputEvent, InputState};

use crate::actions::clock;
use crate::frame::{CloseTop, NextStop, PreviousStop};
use crate::here::the_pc;
use crate::look::{Class, u};
use crate::nav::Spot;
use crate::parts::button::button;
use crate::parts::controls::skeleton;
use crate::parts::empty::empty;
use crate::parts::glide::Glide;
use crate::parts::rows::{Size, Stop, card_height};
use crate::parts::{BAR, Space, layers};
use crate::rules::choosing::{self, Choosing, Field};
use crate::rules::downloads::{Growth, Sections, Tidy, episode_rows};
use crate::rules::episodes::{
    Filter, Found, Listed, Mark, Note, Scene, Search, Spoilers, Stock, Summary, View, shown_number,
};
use crate::rules::show::{Lead, Watching};
use crate::server::downloads::Remove;
use crate::state::fetching::{AccessNow, DownloadsNow, EpisodeList, PrefsOf, ShowPage, Traffic, UpNext};
use crate::state::saved;
use crate::state::store::{self, Look, Watch};

pub use self::kept::{is_revealed, reveal};

use self::bar::{BarAsk, Problem, Sending};
use self::grid::Grid;
use self::rows::{Pull, Tracks};

const JUMP_LINE: f32 = 44.;
const TOOLS: f32 = 60.;
const NOTE: f32 = 48.;
const NOTHING: f32 = 112.;
const BAR_ROOM: f32 = 148.;
const LONG: usize = 100;
const WAIT: Duration = Duration::from_millis(250);
const MINUTE: Duration = Duration::from_secs(60);
const UNFOLDS: Duration = Duration::from_millis(280);
const DIM: f32 = 0.5;
const SEARCH: &str = "episodes.search";
const OPEN: &str = "episodes.open";

type Play = Rc<dyn Fn(i64, &mut Window, &mut App)>;
type Place = Rc<Cell<Bounds<Pixels>>>;

fn left(since: Instant) -> f32 {
    (1. - (since.elapsed().as_secs_f32() / UNFOLDS.as_secs_f32()).min(1.)).powi(3)
}

pub fn leaves_out_filler(show: i64, cx: &App) -> bool {
    kept::no_filler(show, cx)
        .unwrap_or_else(|| store::known(&PrefsOf(show), cx).is_some_and(|prefs| prefs.on("playback.skip_filler")))
}

pub fn leave_out_filler(show: i64, on: impl Into<Option<bool>>, cx: &mut App) {
    kept::keep_no_filler(show, on.into(), cx);
    cx.refresh_windows();
}

#[derive(Default)]
struct Going {
    entry: u64,
    words: String,
}

impl Global for Going {}

pub fn go_to(spot: Spot, words: &str, cx: &mut App) {
    spot.keep(SEARCH, words, cx);
    cx.set_global(Going { entry: spot.entry, words: words.into() });
}

fn going_to(spot: Spot, cx: &mut App) -> Option<String> {
    let going = cx.try_global::<Going>().filter(|going| going.entry == spot.entry && !going.words.is_empty())?;
    let words = going.words.clone();
    cx.set_global(Going::default());
    Some(words)
}

struct Asked {
    mark: Mark,
    yes_first: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Again {
    Mark(bool),
    Download,
    LineUp,
}

struct Seen<'a> {
    scene: &'a Scene<'a>,
    found: &'a Found<'a>,
    view: &'a View,
    total: i64,
}

#[derive(Clone, Default)]
struct Told {
    numbers: Vec<i64>,
    field: Field,
    shown: BTreeMap<i64, i64>,
    summary: Option<Summary>,
    filters: Vec<Filter>,
    both: bool,
    lean: bool,
    spoilers: Option<Spoilers>,
    all: Option<Mark>,
    sortable: bool,
    searchable: bool,
    planned: Option<bool>,
    note: Option<Note>,
    offers: Vec<(String, Vec<i64>)>,
    missing: Vec<i64>,
    here: BTreeSet<i64>,
    through: Option<Mark>,
    bar: Option<choosing::Bar>,
    unsearched: bool,
    ranges: Vec<String>,
    empty: &'static str,
    tile: bool,
    sought: Option<i64>,
    next: Option<i64>,
    guest: bool,
}

impl Told {
    fn bare(&self) -> bool {
        let more = self.sortable || self.spoilers.is_some() || self.all.is_some();
        let finds = self.searchable || self.both || self.filters.len() > 1 || !self.ranges.is_empty();
        !more && !finds && self.field.listed.is_empty()
    }

    fn bar(&self, beside: bool, roomy: bool) -> f32 {
        let gone = if beside { !self.searchable } else { !roomy && self.bare() };
        if gone { 0. } else { TOOLS }
    }
}

pub struct Episodes {
    show: i64,
    spot: Option<Spot>,
    playing: Option<i64>,
    beside: bool,
    pub on_page: bool,
    play: Option<Play>,
    list: Watch<EpisodeList>,
    page: Watch<ShowPage>,
    prefs: Watch<PrefsOf>,
    usual: Watch<PrefsOf>,
    traffic: Watch<DownloadsNow>,
    up_next: Watch<UpNext>,
    access: Watch<AccessNow>,
    stock: Stock,
    stock_of: Option<(Arc<Traffic>, Tidy)>,
    each: f64,
    growth: Growth,
    search: Entity<InputState>,
    typed: String,
    filter: Filter,
    recalled: bool,
    open: bool,
    told: Told,
    grid: Grid,
    turned: Option<Instant>,
    lifts: Option<(f32, Instant)>,
    came: Option<Instant>,
    size: Size,
    picks: Choosing,
    left: Option<Choosing>,
    bar_tall: Rc<Cell<f32>>,
    bar_ask: Option<BarAsk>,
    problem: Option<Problem>,
    sending: Option<Sending>,
    asked: Option<Asked>,
    asked_all: Option<Mark>,
    safe: FocusHandle,
    bar_door: FocusHandle,
    why: bool,
    jump_place: Place,
    show_place: Place,
    more_place: Place,
    wrong: BTreeMap<i64, (SharedString, Again)>,
    at: Option<i64>,
    stop: Option<Stop>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    glide: Glide,
    host: EntityId,
    lives: bool,
    stick: f32,
    here: Bounds<Pixels>,
    scrolled: Pixels,
    pull: Option<Pull>,
    pulled: bool,
    tracks: Tracks,
    before: Option<Pixels>,
    placed: bool,
    wanted: bool,
    jump: Task<()>,
    _minute: Task<()>,
    _typed: Subscription,
}

impl Focusable for Episodes {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Episodes {
    pub fn new(show: i64, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut list = Self::make(show, window, cx);
        list.spot = Some(spot);
        list.typed = spot.note(SEARCH, cx);
        list.open = spot.note(OPEN, cx) == "yes";
        list.wanted = going_to(spot, cx).is_some();
        if !list.wanted {
            list.filter = kept::filter(show, cx);
            list.recalled = true;
        }
        cx.observe_global_in::<Going>(window, move |list, window, cx| {
            let Some(words) = going_to(spot, cx) else { return };
            list.wanted = true;
            if list.typed == words {
                list.redraw(cx);
            } else {
                list.search.update(cx, |search, cx| search.set_value(words, window, cx));
            }
        })
        .detach();
        let typed = list.typed.clone();
        if !typed.is_empty() {
            list.search.update(cx, |search, cx| search.set_value(typed, window, cx));
        }
        list
    }

    pub fn beside(show: i64, playing: i64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut list = Self::make(show, window, cx);
        list.playing = Some(playing);
        list.at = Some(playing);
        list.beside = true;
        list.lives = true;
        list.stick = 0.;
        list
    }

    fn make(show: i64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        kept::start(cx);
        let hint = if Space::of(window).content < 350. { "Search" } else { "Title, 12 or 12-24" };
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let heard = cx.subscribe_in(&search, window, |list, search, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let typed = search.read(cx).value().to_string();
                list.type_in(typed, window, cx);
            }
            InputEvent::PressEnter { .. } => list.search_now(window, cx),
            _ => {}
        });
        let minute = cx.spawn(async move |list, cx| {
            loop {
                cx.background_executor().timer(MINUTE).await;
                if list.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        });
        if let Some(saved) = saved::own(cx) {
            cx.observe(&saved, |list, _, cx| list.redraw(cx)).detach();
        }
        let scroll = ScrollHandle::new();
        Self {
            show,
            spot: None,
            playing: None,
            beside: false,
            on_page: false,
            play: None,
            list: store::watch(EpisodeList(show), cx),
            page: store::watch(ShowPage(show), cx),
            prefs: store::watch(PrefsOf(show), cx),
            usual: store::watch(PrefsOf(0), cx),
            traffic: store::watch(DownloadsNow, cx),
            up_next: store::watch(UpNext, cx),
            access: store::watch(AccessNow, cx),
            stock: Stock::default(),
            stock_of: None,
            each: choosing::episode_bytes(&[], show),
            growth: Growth::default(),
            search,
            typed: String::new(),
            filter: Filter::All,
            recalled: false,
            open: false,
            told: Told::default(),
            grid: Grid::default(),
            turned: None,
            lifts: None,
            came: None,
            size: Size::Usual,
            picks: Choosing::default(),
            left: None,
            bar_tall: Rc::default(),
            bar_ask: None,
            problem: None,
            sending: None,
            asked: None,
            asked_all: None,
            safe: cx.focus_handle(),
            bar_door: cx.focus_handle().tab_stop(true),
            why: false,
            jump_place: Place::default(),
            show_place: Place::default(),
            more_place: Place::default(),
            wrong: BTreeMap::new(),
            at: None,
            stop: None,
            focus: cx.focus_handle().tab_stop(true),
            glide: Glide::new(scroll.clone(), Axis::Vertical),
            scroll,
            host: cx.entity_id(),
            lives: false,
            stick: BAR + JUMP_LINE,
            here: Bounds::default(),
            scrolled: px(0.),
            pull: None,
            pulled: false,
            tracks: Tracks::default(),
            before: None,
            placed: false,
            wanted: false,
            jump: Task::ready(()),
            _minute: minute,
            _typed: heard,
        }
    }

    pub fn live_in(&mut self, scroll: ScrollHandle, glide: Glide, page: EntityId, cx: &mut Context<Self>) {
        (self.scroll, self.glide, self.host, self.lives) = (scroll, glide, page, true);
        cx.notify();
    }

    pub fn stick_at(&mut self, under: f32, cx: &mut Context<Self>) {
        if self.stick != under {
            self.stick = under;
            cx.notify();
        }
    }

    pub fn on_play(&mut self, play: impl Fn(i64, &mut Window, &mut App) + 'static) {
        self.play = Some(Rc::new(play));
    }

    pub fn now_playing(&mut self, episode: i64, cx: &mut Context<Self>) {
        if self.playing != Some(episode) {
            (self.playing, self.at, self.placed) = (Some(episode), Some(episode), false);
            cx.notify();
        }
    }

    pub fn selecting(&self) -> bool {
        self.picks.on
    }

    pub fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.picks.on {
            self.start(None, window, cx);
        }
        self.reach(0., self.grid.top, false, window, cx);
    }

    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.told.searchable {
            return self.focus.focus(window, cx);
        }
        self.search.update(cx, |search, cx| search.focus(window, cx));
        if self.is_below(window) {
            self.reach(0., self.grid.top + self.grid.row, false, window, cx);
        }
    }

    pub fn to_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self.playing.or(self.told.next);
        if let Some(at) = wanted.and_then(|number| self.index_of(number)) {
            self.reach_row(at, true, window, cx);
        }
    }

    fn view(&self, cx: &App) -> View {
        View {
            filter: self.filter,
            search: Search::read(&self.typed),
            no_filler: leaves_out_filler(self.show, cx),
            newest: kept::newest(self.show, cx),
        }
    }

    fn read<T>(&self, cx: &App, run: impl FnOnce(&Seen) -> T) -> Option<T> {
        let list = self.list.data(cx)?;
        let (page, prefs) = (self.page.data(cx), self.prefs.data(cx));
        let clock = clock();
        let unreleased = page.as_ref().is_some_and(|page| page.facts.status == "NOT_YET_RELEASED");
        let listed = Listed::of(&list.items, clock.now_millis, unreleased);
        let skips_filler = prefs.as_ref().map(|prefs| prefs.on("playback.skip_filler"));
        let watching = page.as_ref().map(|page| Watching { page, episodes: &list.items, skips_filler });
        let plays = |watching: &&Watching| !self.beside && matches!(watching.lead(&clock), Lead::Play { .. });
        let next = watching.as_ref().filter(plays).map(Watching::first);
        let total = watching.as_ref().map_or(0, Watching::known_total);
        let queue = self.up_next.data(cx);
        let ours = queue.iter().flat_map(|items| items.iter()).filter(|item| item.anime_id == self.show);
        let lined_up: BTreeSet<i64> = ours.map(|item| item.episode).collect();
        let revealed = kept::revealed(self.show, cx);
        let scene = Scene {
            listed: &listed,
            stock: &self.stock,
            clock: &clock,
            playing: self.playing,
            next,
            lined_up: &lined_up,
            revealed: &revealed,
            removal: self.tidy(cx).mode,
            compact: self.beside,
            guest: self.access.data(cx).is_some_and(|access| !access.host),
        };
        let view = self.view(cx);
        let found = scene.find(&view);
        Some(run(&Seen { scene: &scene, found: &found, view: &view, total }))
    }

    fn tidy(&self, cx: &App) -> Tidy {
        let Some(prefs) = self.prefs.data(cx).or_else(|| self.usual.data(cx)) else {
            return Tidy { mode: Remove::Never, kept_too: false };
        };
        Tidy::new(prefs.word("cache.autodelete"), prefs.word("cache.autodelete_downloads"))
    }

    fn take_stock(&mut self, cx: &App) {
        let Some(traffic) = self.traffic.data(cx) else { return };
        let tidy = self.tidy(cx);
        if self.stock_of.as_ref().is_some_and(|(old, how)| Arc::ptr_eq(old, &traffic) && *how == tidy) {
            return;
        }
        let now = clock().now_millis;
        let rows = episode_rows(&traffic.downloads.items, &mut self.growth, now);
        let sections = Sections::sort(rows, &traffic.queue.items, &BTreeSet::new());
        self.stock = Stock::of(self.show, &sections, &traffic.queue, tidy.kept_too);
        self.each = choosing::episode_bytes(&traffic.downloads.items, self.show);
        self.stock_of = Some((traffic, tidy));
    }

    fn settle_filter(&mut self, cx: &App) {
        if !self.recalled || self.filter == Filter::Downloaded && self.traffic.data(cx).is_none() {
            return;
        }
        let bare = |seen: &Seen| seen.view.search == Search::None && seen.found.rows.is_empty();
        let Some(bare) = self.read(cx, bare) else { return };
        self.recalled = false;
        if bare {
            self.filter = Filter::All;
        }
    }

    fn lay_out(&mut self, window: &Window, cx: &App) {
        self.take_stock(cx);
        self.settle_filter(cx);
        let space = Space::of(window);
        let here = self.prefs.data(cx).is_some_and(|prefs| shows_all(prefs.overrides.get(SPOILERS)));
        let usual = self.usual.data(cx).is_some_and(|prefs| prefs.word(SPOILERS) == "off");
        let (selecting, beside) = (self.picks.on, self.beside);
        let now = self.read(cx, |seen| {
            let (scene, found, view) = (seen.scene, seen.found, seen.view);
            let whole = view.filter == Filter::All && view.search == Search::None && !view.newest && !selecting;
            let next = scene.playing.or(scene.next).and_then(|number| found.index(number));
            let run = grid::folds(found.rows.iter().map(|episode| episode.watched), found.rows.len());
            let folded = if whole && next.is_none_or(|next| next >= run) { run } else { 0 };
            (told(seen, &self.picks, here, usual), folded)
        });
        let (told, folded) = now.unwrap_or_default();
        self.size = match space.class {
            _ if beside => Size::Small,
            Class::L | Class::XL if !told.tile => Size::Card,
            Class::XL => Size::Large,
            _ => Size::Usual,
        };
        let known = f32::from(self.here.size.width) / self.scale(window);
        let width = if beside && known > 0. { known } else { space.content };
        let bar = if selecting { TOOLS } else { told.bar(beside, width >= tools::ROOMY) };
        let trouble = self.problem.is_some() && !selecting;
        let note = if told.note.is_some() || told.unsearched || trouble { NOTE } else { 0. };
        let card = self.size == Size::Card;
        let (top, same_width, row) = (self.grid.top, self.grid.width == width, self.grid.row);
        self.grid = Grid {
            count: told.numbers.len(),
            columns: match card {
                true => grid::cards(width, space.class == Class::XL),
                false if beside => 1,
                false => grid::columns(width).min(match told.shown.len() {
                    0 => usize::MAX,
                    rows => rows,
                }),
            },
            width,
            row: self.size.height(told.tile),
            under: if card { grid::UNDER_CARD } else { grid::GAP },
            top: bar + note,
            folded,
            open: self.open,
        };
        if card {
            self.grid.row = card_height(self.grid.column());
        }
        if beside && row != self.grid.row {
            self.placed = false;
        }
        let old = std::mem::replace(&mut self.told, told);
        if old.numbers.is_empty() || !same_width || cx.reduce_motion() || window.last_input_was_keyboard() {
            (self.lifts, self.came) = (None, None);
            return;
        }
        if top != self.grid.top {
            self.lifts = Some((self.lift() + top - self.grid.top, Instant::now()));
        }
        let one_more_or_less = old.numbers.len().abs_diff(self.told.numbers.len()) == 1;
        if old.numbers != self.told.numbers && !one_more_or_less {
            self.came = Some(Instant::now());
        }
    }

    fn lift(&self) -> f32 {
        self.lifts.map_or(0., |(far, since)| far * left(since))
    }

    fn lit(&self) -> f32 {
        1. - self.came.map_or(0., |since| DIM * left(since))
    }

    fn scale(&self, window: &Window) -> f32 {
        f32::from(window.rem_size()) / 16.
    }

    fn index_of(&self, number: i64) -> Option<usize> {
        self.told.numbers.iter().position(|own| *own == number)
    }

    fn shown_of(&self, number: i64) -> i64 {
        self.told.shown.get(&number).copied().unwrap_or(number)
    }

    fn redraw(&self, cx: &mut Context<Self>) {
        cx.notify();
        if self.host != cx.entity_id() {
            App::notify(cx, self.host);
        }
    }

    fn late(&self, window: &Window) -> f32 {
        let Some(turned) = self.turned else { return 0. };
        let part = (turned.elapsed().as_secs_f32() / UNFOLDS.as_secs_f32()).min(1.);
        let sight = f32::from(window.viewport_size().height) / self.scale(window);
        self.grid.slide(1. - (1. - part).powi(3), sight)
    }

    fn slide_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.turned.take_if(|since| since.elapsed() >= UNFOLDS);
        self.came.take_if(|since| since.elapsed() >= UNFOLDS);
        self.lifts.take_if(|(_, since)| since.elapsed() >= UNFOLDS);
        if self.turned.is_none() && self.came.is_none() && self.lifts.is_none() {
            return;
        }
        let list = cx.entity().downgrade();
        window.on_next_frame(move |_, cx| {
            list.update(cx, |list, cx| list.redraw(cx)).ok();
        });
    }

    fn unfold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = !self.open;
        if let Some(spot) = self.spot {
            spot.keep(OPEN, if self.open { "yes" } else { "" }, cx);
        }
        self.lay_out(window, cx);
        self.redraw(cx);
    }

    fn type_in(&mut self, typed: String, window: &mut Window, cx: &mut Context<Self>) {
        if typed == self.typed {
            return;
        }
        let (was, is) = (Search::read(&self.typed), Search::read(&typed));
        if was == Search::None && is != Search::None {
            self.before = Some(self.scroll.offset().y);
        }
        self.typed = typed;
        if let Some(spot) = self.spot {
            spot.keep(SEARCH, &self.typed, cx);
        }
        self.asked = None;
        self.lay_out(window, cx);
        self.jump = Task::ready(());
        match is {
            Search::None => {
                if let Some(before) = self.before.take() {
                    self.scroll.set_offset(point(self.scroll.offset().x, before));
                }
            }
            Search::Jump(_) => {
                self.jump = cx.spawn_in(window, async move |list, cx| {
                    cx.background_executor().timer(WAIT).await;
                    list.update_in(cx, |list, window, cx| list.search_now(window, cx)).ok();
                });
            }
            _ => self.to_top_if_inside(window),
        }
        self.redraw(cx);
    }

    fn search_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.jump = Task::ready(());
        self.lay_out(window, cx);
        let Some(number) = self.told.sought else { return };
        self.at = Some(number);
        if let Some(at) = self.index_of(number) {
            self.reach_row(at, true, window, cx);
        }
    }

    fn go_there(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_now(window, cx);
        if self.told.sought.is_none() {
            self.reach(0., self.grid.top + self.grid.row, true, window, cx);
        }
    }

    fn set_filter(&mut self, filter: Filter, window: &mut Window, cx: &mut Context<Self>) {
        (self.filter, self.recalled) = (filter, false);
        if self.spot.is_some() {
            kept::keep_filter(self.show, filter, cx);
        }
        self.asked = None;
        self.lay_out(window, cx);
        self.to_top_if_inside(window);
        self.redraw(cx);
    }

    fn set_no_filler(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let show = self.show;
        self.hold(window, cx, |list, cx| {
            kept::keep_no_filler(show, Some(on), cx);
            let field = std::mem::take(&mut list.told.field);
            list.picks.filler_switched(on, &field);
        });
        cx.refresh_windows();
    }

    fn set_newest(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        kept::keep_newest(self.show, on, cx);
        self.lay_out(window, cx);
        self.to_top_if_inside(window);
        self.redraw(cx);
    }

    fn step_over(&self, from: &FocusHandle, to: &FocusHandle, window: &mut Window, cx: &mut Context<Self>) {
        if self.picks.on && self.bar_ask.is_none() && from.is_focused(window) {
            to.focus(window, cx);
        } else {
            cx.propagate();
        }
    }

    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if layers::any(window, cx) {
            return false;
        }
        let typing = self.search.read(cx).presentation().focus_handle().is_focused(window);
        if typing {
            self.focus.focus(window, cx);
        } else if let Some(pull) = self.pull.take() {
            self.pulled = true;
            self.picks = pull.sweep.cancel();
        } else if self.asked.take().is_some() || self.asked_all.take().is_some() || self.bar_ask.take().is_some() {
            self.focus.focus(window, cx);
        } else if self.sending.is_some() || !self.picks.on {
            return false;
        } else {
            self.done(window, cx);
        }
        cx.notify();
        true
    }
}

const SPOILERS: &str = "display.spoilers";

fn shows_all(word: Option<&String>) -> bool {
    word.is_some_and(|word| word == "off")
}

fn named_as_shown(note: Note) -> Note {
    Note { text: note.text.replace("isn't in Downloaded", &format!("isn't on {}", the_pc())), ..note }
}

fn told(seen: &Seen, picks: &Choosing, shown_here: bool, shown_everywhere: bool) -> Told {
    let (scene, found, view) = (seen.scene, seen.found, seen.view);
    let listed = scene.listed;
    let field = Field::of(listed, found, scene.next);
    let narrowed = view.search.narrows() && !scene.compact;
    let stock = scene.stock;
    let last = if picks.on { picks.picked.last() } else { field.listed.iter().max().filter(|_| narrowed) };
    let last = last.and_then(|last| listed.shown.iter().find(|own| own.number == *last));
    let missing = found.rows.iter().filter(|own| {
        narrowed && listed.is_out(own.number) && stock.can_take(own) && !stock.busy.contains(&own.number)
    });
    let here = listed.shown.iter().filter(|own| !stock.can_take(own) || stock.busy.contains(&own.number));
    Told {
        here: here.map(|own| own.number).collect(),
        numbers: found.rows.iter().map(|own| own.number).collect(),
        offers: if narrowed { picks.offers(found, &field) } else { Vec::new() },
        missing: missing.map(|own| own.number).collect(),
        through: last.filter(|own| !own.watched).map(|own| scene.mark(own)),
        bar: picks.on.then(|| picks.bar(&field)),
        field,
        shown: listed.shown.iter().map(|own| (own.number, shown_number(own))).collect(),
        summary: (!scene.compact && listed.out().next().is_some()).then(|| scene.summary(seen.total)),
        filters: scene.filters(view.filter),
        both: !scene.compact && listed.has_both(),
        lean: found.lean,
        spoilers: scene.spoilers(shown_here, shown_everywhere),
        all: scene.mark_all(),
        sortable: listed.sortable(),
        searchable: listed.searchable(),
        planned: listed.planned(),
        note: scene.note(view, found, seen.total).map(named_as_shown),
        unsearched: found.unsearched,
        ranges: if found.rows.len() > LONG { found.ranges(LONG) } else { Vec::new() },
        empty: match scene.empty(view, found) {
            "Nothing downloaded yet." if !crate::here::alone() => "Nothing on the PC yet.",
            words => words,
        },
        tile: !listed.stills(),
        sought: found.sought,
        next: scene.next,
        guest: scene.guest,
    }
}

impl Render for Episodes {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.list.look(cx);
        self.lay_out(window, cx);
        self.slide_on(window, cx);
        let late = self.late(window);
        let words = look.words().map(str::to_string).unwrap_or_default();
        let body = match look {
            Look::Shown(list) | Look::Old(list, _) if !list.items.is_empty() => self.body(late, cx).into_any_element(),
            Look::Loading | Look::Away if self.size == Size::Card => {
                let (wide, columns) = (self.grid.column(), self.grid.columns);
                let line = |row: usize| {
                    div().flex().gap(u(grid::BETWEEN)).children((0..columns).map(move |column| {
                        let bone = skeleton(("waiting", row * columns + column)).block(wide, wide * 9. / 16.);
                        div().pb(u(self::grid::UNDER_CARD + 68.)).child(bone)
                    }))
                };
                div().pt(u(TOOLS)).children((0..3).map(line)).into_any_element()
            }
            Look::Loading | Look::Away => {
                let (height, count) = (self.size.height(false), if self.beside { 8 } else { 6 });
                div()
                    .pt(u(if self.beside { 0. } else { TOOLS }))
                    .flex()
                    .gap(u(grid::BETWEEN))
                    .children((0..self.grid.columns.max(1)).map(|column| {
                        let rows = skeleton(("waiting", column)).rows(height, (136., 76.), count);
                        div().flex_1().min_w_0().child(rows)
                    }))
                    .into_any_element()
            }
            Look::Failed(_) => empty("cloud-off", "Couldn't load the episodes")
                .line(words)
                .button(button("again", "Try again").main().on_click(cx.listener(|list, _, _, cx| list.list.again(cx))))
                .into_any_element(),
            _ => {
                let early = self.page.data(cx).is_some_and(|page| page.facts.status == "NOT_YET_RELEASED");
                let first = button("first", "Try episode 1 anyway").on_click(cx.listener(|list, _, window, cx| {
                    list.start_playing(1, window, cx);
                }));
                let told = if early {
                    empty("calendar-days", "Not out yet")
                        .line("Episodes show up here once they have a date.")
                        .button(first)
                } else {
                    empty("list-video", "No episode list for this show yet.").button(first.main())
                };
                told.into_any_element()
            }
        };
        let all = div()
            .id("episodes")
            .role(Role::Group)
            .aria_label("Episodes")
            .w_full()
            .on_action(cx.listener(|list, _: &CloseTop, window, cx| {
                if !list.escape(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|list, _: &NextStop, window, cx| {
                list.step_over(&list.focus.clone(), &list.bar_door.clone(), window, cx);
            }))
            .on_action(cx.listener(|list, _: &PreviousStop, window, cx| {
                list.step_over(&list.bar_door.clone(), &list.focus.clone(), window, cx);
            }))
            .on_key_down(cx.listener(|list, event, window, cx| list.key(event, window, cx)))
            .child(body);
        if !self.beside {
            return all.into_any_element();
        }
        let roll = div()
            .id("episodes-roll")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll);
        div().relative().size_full().child(roll.px(u(12.)).child(all)).child(self.glide.wheel()).into_any_element()
    }
}

impl Episodes {
    fn body(&self, late: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let nothing = if self.grid.count == 0 { NOTHING } else { 0. };
        let room = if self.picks.on { self.bar_room() } else { 0. };
        let height = self.grid.height() + late + self.lift() + nothing + room;
        let (before, after) = (cx.entity(), cx.entity());
        let lens = canvas(
            move |bounds, window, cx| {
                let mut parts = before.update(cx, |list, cx| list.draw(late, bounds, window, cx));
                for (place, size, part) in &mut parts {
                    part.layout_as_root(size.map(gpui::AvailableSpace::Definite), window, cx);
                    part.prepaint_at(*place, window, cx);
                }
                parts
            },
            move |_, mut parts, window, cx| {
                Self::listen(&after, window, cx);
                for (_, _, part) in &mut parts {
                    part.paint(window, cx);
                }
            },
        );
        div().w_full().children(self.planned_line(cx)).children(self.summary_line(cx)).child(lens.w_full().h(u(height)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_episode_is_named_like_the_filter() {
        let note = |text: &str| Note { text: text.into(), show_all: true, drop_no_filler: false };
        assert_eq!(named_as_shown(note("Episode 7 isn't in Downloaded.")), note("Episode 7 isn't on the PC."));
        assert_eq!(named_as_shown(note("No episode 70.")), note("No episode 70."));
    }
}
