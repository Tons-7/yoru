mod acts;
mod board;
mod device;
mod draw;
mod face;
mod free;
mod keys;
mod log;
mod menus;
mod now;
mod room;
mod row;
mod tidy;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, Pixels, SharedString, Subscription, Task, TextRun, Window,
    font, px,
};
use gpui_kit::component::input::{InputEvent, InputState};

use self::board::{Body, Column, Line, Plan};
use self::face::{Face, Fit};
use self::room::Room;
use super::Page;
use super::episodes::is_revealed;
use super::library::roll::Tuck;
use super::settings::own;
use crate::actions::Picked;
use crate::look::{self, Class};
use crate::nav::Spot;
use crate::parts::glide::Glide;
use crate::parts::{NARROW, Space, below, layers};
use crate::rules::activity::{Clock, SpeedUnit};
use crate::rules::downloads::{
    Block, Folds, Growth, Item, Lane, Notice, Row, SavedHere, Scene, Sections, Sort, View, all_stopped, episode_rows,
    notices,
};
use crate::server::devices::Access;
use crate::server::downloads::{Better, Queue};
use crate::server::episodes::ShowFacts;
use crate::server::schedule::Held;
use crate::server::settings::Prefs;
use crate::state::fetching::{
    AccessNow, BetterCopies, DownloadsNow, DriveSpace, EpisodeFacts, HeldReleases, PrefsOf, Traffic,
};
use crate::state::places::Place;
use crate::state::saved;
use crate::state::store::{self, Change, Look, Watch, Why, watch};

#[allow(unused_imports)]
pub use now::now;

pub fn keep_log(cx: &mut App) {
    log::log(cx);
}

const SORT: &str = "yoru.downloads.sort";
const STILL: Duration = Duration::from_millis(2500);
const LOOK_AGAIN: Duration = Duration::from_millis(600);
const TICK: Duration = Duration::from_secs(30);
const DOUBT: Duration = Duration::from_secs(3);
const ASK_AGAIN: Duration = Duration::from_secs(10);
const LIST: f32 = 860.;
const LIST_WIDE: f32 = 1000.;
const SHELF_WIDE: f32 = 960.;
const ROOM: f32 = 300.;
const ROOM_WIDE: f32 = 312.;
const MOST_LENGTHS: usize = 600;

type Places = Rc<RefCell<HashMap<String, Bounds<Pixels>>>>;

pub fn now_millis() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

fn offset(at: i64) -> i64 {
    let zone = jiff::tz::TimeZone::system();
    jiff::Timestamp::from_millisecond(at).map_or(0, |at| i64::from(zone.to_offset(at).seconds()) * 1000)
}

pub fn clock() -> Clock<'static> {
    let twelve_hours = !crate::system::motion::day_clock();
    Clock { now: now_millis(), twelve_hours, offset: &offset }
}

pub fn unit(prefs: Option<&Prefs>) -> SpeedUnit {
    SpeedUnit::from_setting(prefs.map_or("", |prefs| prefs.word("display.speed")))
}

#[derive(Clone, Default)]
struct Told {
    traffic: Option<Arc<Traffic>>,
    holds: Option<Arc<Vec<Held>>>,
    offers: Option<Arc<Vec<Better>>>,
    prefs: Option<Arc<Prefs>>,
    facts: Option<Arc<BTreeMap<String, ShowFacts>>>,
    access: Option<Arc<Access>>,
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
        same(&self.traffic, &other.traffic)
            && same(&self.holds, &other.holds)
            && same(&self.offers, &other.offers)
            && same(&self.prefs, &other.prefs)
            && same(&self.facts, &other.facts)
            && same(&self.access, &other.access)
    }

    fn queue(&self) -> Option<&Queue> {
        self.traffic.as_deref().map(|traffic| &*traffic.queue)
    }

    fn host(&self) -> bool {
        self.access.as_ref().is_none_or(|access| access.host)
    }

    fn at_once(&self) -> i64 {
        self.prefs.as_ref().map_or(1, |prefs| prefs.number("downloads.parallel")).max(1)
    }
}

struct Watches {
    traffic: Watch<DownloadsNow>,
    facts: Watch<EpisodeFacts>,
    holds: Watch<HeldReleases>,
    offers: Watch<BetterCopies>,
    prefs: Watch<PrefsOf>,
    access: Watch<AccessNow>,
}

pub struct Downloads {
    spot: Spot,
    focus: FocusHandle,
    watches: Watches,
    told: Told,
    room: Entity<Room>,
    query: Entity<InputState>,
    words: String,
    searching: bool,
    growth: Growth,
    sort: Sort,
    folds: Folds,
    open: BTreeSet<String>,
    sections: Sections,
    blocks: Vec<Block>,
    line: Vec<Item>,
    lane: Lane,
    columns: [Column; 2],
    tuck: Tuck,
    space: Option<(Space, f32)>,
    below: f32,
    lengths: HashMap<(String, u32), usize>,
    stale: bool,
    thaw: bool,
    still: Option<Instant>,
    waiting: Task<()>,
    under: Option<String>,
    pressed: Option<String>,
    at: Option<String>,
    at_place: usize,
    stop: Option<usize>,
    follow: bool,
    seek: bool,
    picked: Picked<String>,
    bar: Option<(Vec<Row>, usize)>,
    over: Option<String>,
    places: Places,
    spoken: SharedString,
    free_up: bool,
    failed: bool,
    asking: bool,
    side: Option<device::Side>,
    wanted: Option<bool>,
    here: bool,
    saved: Option<SavedHere>,
    _saved: Option<Subscription>,
    _doubt: Task<()>,
    _tick: Task<()>,
    _heard: [Subscription; 2],
}

impl Downloads {
    pub fn new(place: &Place, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search downloads"));
        let typed = cx.subscribe(&query, |page, query, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                page.words = query.read(cx).value().to_string();
                page.rebuild(cx);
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
                let missing = page.update(cx, |page: &mut Self, cx| page.ask_itself(cx));
                if !missing.unwrap_or(false) {
                    return;
                }
                wait = ASK_AGAIN;
            }
        });
        let log = log::log(cx);
        let finished = cx.observe(&log, |page: &mut Self, log, cx| {
            page.spoken = log.read(cx).said().to_string().into();
            page.stale = true;
            cx.notify();
        });
        let heard = saved::own(cx).map(|own| cx.observe(&own, |page: &mut Self, _, cx| page.saved_changed(cx)));
        let noted = spot.note("sort", cx);
        let sort = if noted.is_empty() { Sort::from_word(&own::get(SORT, cx)) } else { Sort::from_word(&noted) };
        let open = spot.note("open", cx).split(' ').filter(|key| !key.is_empty()).map(String::from).collect();
        let mut page = Self {
            spot,
            focus: cx.focus_handle().tab_stop(true),
            watches: Watches {
                traffic: watch(DownloadsNow, cx),
                facts: watch(EpisodeFacts, cx),
                holds: watch(HeldReleases, cx),
                offers: watch(BetterCopies(0), cx),
                prefs: watch(PrefsOf(0), cx),
                access: watch(AccessNow, cx),
            },
            told: Told::default(),
            room: cx.new(Room::new),
            query,
            words: String::new(),
            searching: false,
            growth: Growth::default(),
            sort,
            folds: Folds::default(),
            open,
            sections: Sections::default(),
            blocks: Vec::new(),
            line: Vec::new(),
            lane: Lane::new(&[], &[], &Folds::default()),
            columns: Default::default(),
            tuck: Tuck::default(),
            space: None,
            below: 0.,
            lengths: HashMap::new(),
            stale: true,
            thaw: false,
            still: None,
            waiting: Task::ready(()),
            under: None,
            pressed: None,
            at: None,
            at_place: 0,
            stop: None,
            follow: false,
            seek: false,
            picked: Picked::default(),
            bar: None,
            over: None,
            places: Places::default(),
            spoken: SharedString::default(),
            free_up: false,
            failed: false,
            asking: false,
            side: device::Side::new(cx),
            wanted: None,
            here: false,
            saved: saved::on_device(cx),
            _saved: heard,
            _doubt: doubt,
            _tick: tick,
            _heard: [typed, finished],
        };
        page.placed(place, cx);
        page
    }

    fn placed(&mut self, place: &Place, cx: &mut Context<Self>) {
        if let Place::Downloads(place) = place {
            self.free_up = place.free_up;
            self.wanted = self.side_kept(cx).or(place.this_device.then_some(true));
        }
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        (self.stale, self.thaw) = (true, true);
        cx.notify();
    }

    fn known(&self, cx: &App) -> Told {
        let own = &self.watches;
        Told {
            traffic: own.traffic.data(cx),
            holds: own.holds.data(cx),
            offers: own.offers.data(cx),
            prefs: own.prefs.data(cx),
            facts: own.facts.data(cx),
            access: own.access.data(cx),
        }
    }

    fn scene<R>(&self, cx: &App, seen: impl FnOnce(&Scene) -> R) -> R {
        let revealed = |id: i64, episode: i64| is_revealed(id, episode, cx);
        let empty = Queue::default();
        let queue = self.told.queue().unwrap_or(&empty);
        seen(&Scene {
            clock: clock(),
            unit: unit(self.told.prefs.as_deref()),
            host: self.told.host(),
            saved: self.saved.as_ref(),
            kept_too: acts::tidy(cx).kept_too,
            stopped: all_stopped(queue),
            searching: !self.words.trim().is_empty(),
            queue: &queue.items,
            line: &self.line,
            facts: self.told.facts.as_deref(),
            facts_old: !matches!(self.watches.facts.look(cx), Look::Shown(_)),
            revealed: &revealed,
        })
    }

    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let told = self.known(cx);
        let space = (Space::of(window), f32::from(window.rem_size()));
        let room = below(cx);
        let same_space = self.below == room
            && self.space.is_some_and(|(own, rem)| {
                own.class == space.0.class && own.content == space.0.content && rem == space.1
            });
        self.below = room;
        if !self.stale && same_space && self.told.same(&told) {
            return;
        }
        let still = !std::mem::take(&mut self.thaw) && same_space && self.holds_still(window, cx);
        self.told = told;
        self.space = Some(space);
        self.stale = false;
        self.sort_out(cx);
        self.lay_out(still, !same_space, window, cx);
        if still {
            self.look_again(window, cx);
        }
    }

    fn holds_still(&self, window: &Window, cx: &App) -> bool {
        let pointer = self.still.is_some_and(|at| at.elapsed() < STILL);
        pointer || cx.has_active_drag() || layers::any(window, cx)
    }

    fn look_again(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.waiting = cx.spawn_in(window, async move |page, cx| {
            loop {
                cx.background_executor().timer(LOOK_AGAIN).await;
                let done = page.update_in(cx, |page, window, cx| {
                    let free = !page.holds_still(window, cx);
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

    fn sort_out(&mut self, cx: &mut Context<Self>) {
        let now = now_millis();
        let traffic = self.told.traffic.clone().unwrap_or_default();
        let rows = episode_rows(&traffic.downloads.items, &mut self.growth, now);
        self.sections = Sections::sort(rows, &traffic.queue.items, &BTreeSet::new());
        let view = View {
            items: &traffic.downloads.items,
            sections: &self.sections,
            holds: self.told.holds.as_ref().map_or(&[], |holds| holds.as_slice()),
            offers: self.told.offers.as_ref().map_or(&[], |offers| offers.as_slice()),
            order: None,
            search: &self.words,
            sort: self.sort,
            at_once: self.told.at_once() as usize,
            tidy: acts::tidy(cx),
        };
        let (blocks, line) = (view.blocks(), view.line());
        self.lane = Lane::new(&line, &blocks, &self.folds);
        (self.blocks, self.line) = (blocks, line);
        let pickable = |row: &&Row| !row.pinned;
        let alive: BTreeSet<&str> =
            self.sections.finished.iter().filter(pickable).map(|row| row.key.as_str()).collect();
        self.picked.keep_only(|key| alive.contains(key.as_str()));
        if self.picked.on && alive.is_empty() {
            self.picked.stop();
        }
    }

    fn lay_out(&mut self, still: bool, resized: bool, window: &mut Window, cx: &mut Context<Self>) {
        let instant = resized || cx.reduce_motion() || window.last_input_was_keyboard();
        let done = if self.words.trim().is_empty() { log::log(cx).read(cx).list().to_vec() } else { Vec::new() };
        let why = board::why_waiting(&self.sections, self.told.at_once() as usize, self.notice().is_some());
        let later = board::planned(self.told.queue().map_or(&[], |queue| queue.later.as_slice()), &self.words);
        let plan =
            Plan { blocks: &self.blocks, folds: &self.folds, open: &self.open, done: &done, later: &later, why: &why };
        let (mut busy, mut shelf) = plan.lines();
        if !self.two_columns() {
            busy.append(&mut shelf);
        }
        let room = store::known(&DriveSpace, cx);
        let pressed = self.pressed.take();
        for (at, mut lines) in [busy, shelf].into_iter().enumerate() {
            if still {
                let old: Vec<Line> =
                    self.columns[at].lines.iter().filter(|line| line.body != Body::End).cloned().collect();
                lines = board::keep_still(&old, lines, |line| board::went(line, &self.sections));
            }
            if !lines.is_empty() {
                lines.push(board::end());
            }
            let wide = self.list_width(at);
            let faces: Vec<Face> =
                self.scene(cx, |scene| lines.iter().map(|line| face::face(line, scene, room.as_deref())).collect());
            let mut heights = Vec::with_capacity(lines.len());
            for (line, face) in lines.iter().zip(&faces) {
                let notes = self.note_lines(line, face, wide, window, cx);
                let more = if line.body == Body::End { self.below } else { 0. };
                let tall = face::tall(line, &face.card, notes, Fit::of(wide));
                let more = more + self.heading_grows(line, wide, window);
                heights.push(line.height(tall, self.picked.on) + more);
            }
            let unit = f32::from(window.rem_size()) / 16.;
            let column = &mut self.columns[at];
            let (old, seen) = (column.places(), column.scrolled());
            column.fill(lines, &heights, unit, pressed.as_deref(), self.under.as_deref());
            if instant {
                column.moves.stop();
            } else {
                let new = column.places();
                column.moves.start(&old, &new, (column.scrolled() - seen) / unit);
            }
            column.faces = faces;
        }
        self.keep_current(window, cx);
    }

    fn heading_grows(&mut self, line: &Line, wide: f32, window: &Window) -> f32 {
        const SMALL: (f32, f32) = (13., 18.);
        let Body::Group(head) = &line.body else { return 0. };
        if wide >= NARROW {
            return 0.;
        }
        let words: Vec<SharedString> = head.under().map(SharedString::from).collect();
        let lines: usize = words.iter().map(|words| self.lines_of(words, wide, SMALL.0, window)).sum();
        let kept = if head.note.is_empty() { 0. } else { board::NOTE + 4. };
        lines as f32 * SMALL.1 + 4. - kept
    }

    fn note_lines(&mut self, line: &Line, face: &Face, wide: f32, window: &Window, cx: &App) -> usize {
        let fit = Fit::of(wide);
        let wraps = face::wrapping(line, &face.card, fit);
        if face.notes.is_empty() && wraps.iter().all(Option::is_none) {
            return 0;
        }
        let taps = face::taps_wide(&face::taps(line, &face.card, wide, cx));
        let wide = (wide - row::before_words(line, fit) - row::AFTER - taps).max(80.);
        let notes: usize = face.notes.iter().map(|note| self.lines_of(&note.text, wide, fit.under.0, window)).sum();
        let more = wraps.iter().flatten().map(|words| self.lines_of(words, wide, fit.under.0, window) - 1);
        notes + more.sum::<usize>()
    }

    fn lines_of(&mut self, text: &SharedString, wide: f32, size: f32, window: &Window) -> usize {
        let one = f32::from(window.rem_size()) / 16.;
        let key = (text.to_string(), (wide * one) as u32);
        if let Some(lines) = self.lengths.get(&key) {
            return *lines;
        }
        let run = TextRun {
            len: text.len(),
            font: font(look::TEXT),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_text(text.clone(), px(size * one), &[run], Some(px(wide * one)), None);
        let lines = shaped.map_or(1, |all| all.iter().map(|line| line.wrap_boundaries.len() + 1).sum::<usize>());
        let lines = lines.clamp(1, face::LONGEST);
        if self.lengths.len() >= MOST_LENGTHS {
            self.lengths.clear();
        }
        self.lengths.insert(key, lines);
        lines
    }

    fn two_columns(&self) -> bool {
        self.space.is_some_and(|(space, _)| space.class == Class::XL)
    }

    fn narrow(&self) -> bool {
        self.space.is_some_and(|(space, _)| space.narrow())
    }

    fn beside(&self) -> bool {
        self.space.is_some_and(|(space, _)| matches!(space.class, Class::L | Class::XL))
    }

    fn gap(&self) -> f32 {
        if self.two_columns() { 40. } else { 32. }
    }

    fn list_width(&self, column: usize) -> f32 {
        let Some((space, _)) = self.space else { return LIST };
        match space.class {
            Class::XL => {
                let left = space.content - ROOM_WIDE - 2. * self.gap();
                let part = if column == 0 { LIST_WIDE } else { SHELF_WIDE };
                left * part / (LIST_WIDE + SHELF_WIDE)
            }
            Class::L => space.content - ROOM - self.gap(),
            _ => space.content,
        }
    }

    fn find(&self, key: &str) -> Option<(usize, usize)> {
        self.columns.iter().enumerate().find_map(|(column, own)| Some((column, own.place(key)?)))
    }

    fn notice(&self) -> Option<Notice> {
        let traffic = self.told.traffic.as_deref()?;
        let all = notices(traffic.downloads.engine.as_ref(), &traffic.queue, &self.sections, self.told.host());
        all.into_iter().next()
    }

    fn nothing_here(&self) -> bool {
        let empty = |traffic: &Arc<Traffic>| {
            traffic.downloads.items.is_empty() && traffic.queue.items.is_empty() && traffic.queue.later.is_empty()
        };
        self.told.traffic.as_ref().is_some_and(empty)
            && self.told.holds.as_ref().is_none_or(|holds| holds.is_empty())
            && self.told.offers.as_ref().is_none_or(|offers| offers.is_empty())
    }

    fn not_refreshed(&self, cx: &App) -> bool {
        matches!(self.watches.traffic.look(cx), Look::Old(_, Why::Failed(_) | Why::Away))
    }

    fn ask_itself(&mut self, cx: &mut Context<Self>) -> bool {
        if self.watches.traffic.data(cx).is_some() {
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
        Change::new(|yoru| yoru.downloads().and_then(|_| yoru.queue()))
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
        cx.notify();
        self.watches.traffic.again(cx);
        self.watches.facts.again(cx);
        self.watches.holds.again(cx);
    }
}

impl Focusable for Downloads {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Page for Downloads {
    fn rolls(&self) -> Vec<Glide> {
        if let Some(side) = self.side.as_ref().filter(|_| self.here) {
            return vec![side.glide.clone()];
        }
        self.columns.iter().map(|column| column.glide.clone()).collect()
    }

    fn changed(&mut self, place: &Place, _: &mut Window, cx: &mut Context<Self>) {
        self.forget_side(cx);
        self.placed(place, cx);
        cx.notify();
    }

    fn shown_again(&mut self, place: &Place, _: &mut Window, cx: &mut Context<Self>) {
        self.placed(place, cx);
        self.rebuild(cx);
    }

    fn refresh(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.try_again(cx);
        self.watches.offers.again(cx);
        self.room.update(cx, |room, cx| room.again(cx));
    }

    fn to_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(side) = self.side.as_ref().filter(|_| self.here) {
            let down = side.scrolled();
            side.glide.go(0., cx.entity_id(), window, cx);
            return down;
        }
        let down = self.columns.iter().any(|column| column.scrolled() > 1.);
        for column in &self.columns {
            column.glide.go(0., cx.entity_id(), window, cx);
        }
        down
    }
}
