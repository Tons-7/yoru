#![allow(dead_code)]

use std::any::{Any, TypeId};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::{mpsc, oneshot};
use gpui::{
    AnyEntity, App, AppContext, Context, Entity, EntityId, EventEmitter, Global, Subscription, Task, WeakEntity,
};

use super::fetching::{Ask, Disk, DownloadsNow, Moment, NewestNotes, Pool, Rank, Ticket, Traffic, fetch};
use super::{pc, undo};
use crate::rules::options::SIGNED_OUT_PAGE;
use crate::server::live::{Live, News, Reach, Stale, Topic};
use crate::server::{Answer, Client, Fault, Reply, Trouble, freshness, now_seconds};

const MOST_RESTING: usize = 80;
const REFRESH_TURNS: usize = 7;
const FED_EDIT: Duration = Duration::from_secs(3);
const LAST_CHANGES: Duration = Duration::from_secs(3);
const CHANGES_ON_LEAVING: Duration = Duration::from_millis(800);
const LANDING: Duration = Duration::from_secs(60);
const SLOW: Duration = Duration::from_millis(500);
const ONLY_IN_EVERYTHING: Topic = Topic::Accounts;
const BROKEN: &str = "That didn't load. Try again.";

#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    Updating,
    Before,
    Saved(i64),
    Failed(Arc<Fault>),
    Away,
}

#[derive(Debug)]
pub enum Look<T> {
    Loading,
    Shown(Arc<T>),
    Old(Arc<T>, Why),
    Failed(Arc<Fault>),
    Away,
}

impl<T> Clone for Look<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Loading => Self::Loading,
            Self::Shown(data) => Self::Shown(data.clone()),
            Self::Old(data, why) => Self::Old(data.clone(), why.clone()),
            Self::Failed(fault) => Self::Failed(fault.clone()),
            Self::Away => Self::Away,
        }
    }
}

impl<T> Look<T> {
    pub fn data(&self) -> Option<&Arc<T>> {
        match self {
            Self::Shown(data) | Self::Old(data, _) => Some(data),
            _ => None,
        }
    }

    pub fn words(&self) -> Option<&str> {
        match self {
            Self::Failed(fault) | Self::Old(_, Why::Failed(fault)) => Some(&fault.words),
            _ => None,
        }
    }
}

impl<T: PartialEq> Look<T> {
    fn same(&self, other: &Self) -> bool {
        let alike = |a: &Arc<T>, b: &Arc<T>| Arc::ptr_eq(a, b) || a == b;
        match (self, other) {
            (Self::Loading, Self::Loading) | (Self::Away, Self::Away) => true,
            (Self::Shown(a), Self::Shown(b)) => alike(a, b),
            (Self::Old(a, why), Self::Old(b, other)) => why == other && alike(a, b),
            (Self::Failed(a), Self::Failed(b)) => a == b,
            _ => false,
        }
    }
}

#[derive(Clone)]
enum Word {
    Stale(Stale),
    Reach,
    Visible,
}

struct Edit<A: Ask> {
    id: u64,
    apply: Rc<dyn Fn(&A, &mut A::Got)>,
}

impl<A: Ask> Clone for Edit<A> {
    fn clone(&self) -> Self {
        Self { id: self.id, apply: self.apply.clone() }
    }
}

fn edited<A: Ask>(ask: &A, base: &Arc<A::Got>, edits: &[Edit<A>]) -> Arc<A::Got> {
    if edits.is_empty() {
        return base.clone();
    }
    let mut copy = (**base).clone();
    edits.iter().for_each(|edit| (edit.apply)(ask, &mut copy));
    if copy == **base { base.clone() } else { Arc::new(copy) }
}

struct Table<A: Ask> {
    slots: HashMap<A, WeakEntity<Slot<A>>>,
    edits: Vec<Edit<A>>,
}

pub struct Store {
    yoru: Client,
    pool: Pool,
    disk: Option<Arc<Disk>>,
    live: Live,
    tell: mpsc::UnboundedSender<News>,
    reach: Reach,
    hidden: bool,
    tables: HashMap<TypeId, Box<dyn Any>>,
    resting: VecDeque<AnyEntity>,
    updating: HashSet<EntityId>,
    lines: HashMap<&'static str, (usize, Stale)>,
    changes: u64,
    prefs_changed: u64,
    fed: Vec<AnyEntity>,
}

impl EventEmitter<Word> for Store {}

struct Here(Entity<Store>);

impl Global for Here {}

pub fn here(cx: &App) -> Entity<Store> {
    cx.global::<Here>().0.clone()
}

pub fn start(yoru: Client, folder: Option<PathBuf>, cx: &mut App) {
    if cx.has_global::<Here>() {
        undo::finish_all(cx);
    }
    let (tell, mut news) = mpsc::unbounded();
    let live = Live::start(yoru.clone(), {
        let tell = tell.clone();
        move |word| drop(tell.unbounded_send(word))
    });
    let disk = folder.map(|folder| Arc::new(Disk::open(&folder, yoru.base())));
    let store = cx.new(|_| Store {
        yoru,
        pool: Pool::default(),
        disk,
        live,
        tell,
        reach: Reach::Fine,
        hidden: false,
        tables: HashMap::new(),
        resting: VecDeque::new(),
        updating: HashSet::new(),
        lines: HashMap::new(),
        changes: 0,
        prefs_changed: 0,
        fed: Vec::new(),
    });
    cx.set_global(Here(store.clone()));
    undo::start(cx);
    let fed = vec![slot(NewestNotes, cx).into_any(), slot(DownloadsNow, cx).into_any()];
    let from = store.downgrade();
    store.update(cx, |store, _| store.fed = fed);
    cx.spawn(async move |cx| {
        while let Some(word) = news.next().await {
            let Some(store) = from.upgrade() else { return };
            cx.update(|cx| hear(word, &store, cx));
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        undo::finish_all(cx);
        here(cx).read(cx).pool.finish_changes(LAST_CHANGES);
        async {}
    })
    .detach();
}

fn hear(word: News, store: &Entity<Store>, cx: &mut App) {
    if *store != here(cx) {
        return;
    }
    match word {
        News::Stale(stale) => store.update(cx, |store, cx| store.age(stale, cx)),
        News::Notes(notes) => slot(NewestNotes, cx).update(cx, |slot, cx| slot.put(notes, None, cx)),
        News::Downloads(downloads, queue, begun) => {
            let traffic = Arc::new(Traffic { downloads, queue });
            slot(DownloadsNow, cx).update(cx, |slot, cx| slot.put(traffic, Some(begun), cx));
        }
        News::NoNotes(fault) => slot(NewestNotes, cx).update(cx, |slot, cx| slot.lose(fault, cx)),
        News::NoDownloads(fault) => slot(DownloadsNow, cx).update(cx, |slot, cx| slot.lose(fault, cx)),
        News::Reach(reach) => store.update(cx, |store, cx| {
            store.reach = in_plain_words(reach, pc::now().is_some());
            cx.emit(Word::Reach);
            cx.notify();
        }),
    }
}

pub fn make_old(stale: Stale, cx: &mut App) {
    if stale.is_empty() {
        return;
    }
    here(cx).update(cx, |store, cx| {
        if stale.touches(Topic::Notes, None) || stale.touches(Topic::Downloads, None) {
            store.live.check_now();
        }
        store.age(stale, cx);
    });
}

pub fn set_visible(visible: bool, cx: &mut App) {
    here(cx).update(cx, |store, cx| {
        if store.hidden == visible {
            store.hidden = !visible;
            store.live.set_visible(visible);
            cx.emit(Word::Visible);
        }
    });
}

pub fn looked_at(cx: &mut App) {
    here(cx).update(cx, |store, cx| {
        if !store.hidden {
            cx.emit(Word::Visible);
        }
    });
}

pub fn put_away(cx: &mut App) {
    if undo::send_waiting(cx) {
        here(cx).read(cx).pool.finish_changes(CHANGES_ON_LEAVING);
    }
    set_visible(false, cx);
}

pub fn follow_changes(cx: &App) {
    let store = here(cx).read(cx);
    let tell = store.tell.clone();
    store.live.follow_changes(store.yoru.clone(), move |word| drop(tell.unbounded_send(word)));
}

pub fn try_again(cx: &App) {
    here(cx).read(cx).live.check_now();
}

fn cut_off(fault: &Fault) -> bool {
    fault.away() || matches!(fault.trouble, Trouble::NotPaired | Trouble::NotApproved)
}

fn in_plain_words(reach: Reach, on_a_pc: bool) -> Reach {
    match reach {
        Reach::Shut(fault) if on_a_pc && fault.trouble == Trouble::NotPaired => {
            Reach::Shut(Fault { words: SIGNED_OUT_PAGE.into(), ..fault })
        }
        reach => reach,
    }
}

pub fn alert_switched(cx: &App) {
    here(cx).read(cx).live.alert_switched();
}

pub fn known<A: Ask>(ask: &A, cx: &App) -> Option<Arc<A::Got>> {
    here(cx).read(cx).find(ask)?.read(cx).look.data().cloned()
}

pub fn is_current<A: Ask>(ask: &A, cx: &App) -> bool {
    here(cx).read(cx).find(ask).is_some_and(|slot| {
        let slot = slot.read(cx);
        !slot.stale || slot.watchers > 0
    })
}

pub fn amend<A: Ask>(apply: impl Fn(&A, &mut A::Got) + 'static, cx: &mut App) {
    let edit = Edit { id: 0, apply: Rc::new(apply) };
    for slot in here(cx).read(cx).slots::<A>() {
        slot.update(cx, |slot, cx| {
            slot.bake(&edit, cx);
            slot.redraw(cx);
        });
    }
}

impl Store {
    pub fn yoru(&self) -> &Client {
        &self.yoru
    }

    pub fn reach(&self) -> &Reach {
        &self.reach
    }

    pub fn prefs_changed(&self) -> u64 {
        self.prefs_changed
    }

    fn age(&mut self, stale: Stale, cx: &mut Context<Self>) {
        self.prefs_changed += u64::from(stale.touches(Topic::Prefs, None));
        cx.emit(Word::Stale(stale));
    }

    pub fn saved_since(&self) -> Option<i64> {
        self.yoru.catalogue_saved()
    }

    pub fn updating(&self) -> bool {
        !self.updating.is_empty()
    }

    pub fn hidden(&self) -> bool {
        self.hidden
    }

    fn table<A: Ask>(&mut self) -> &mut Table<A> {
        let fresh = || Box::new(Table::<A> { slots: HashMap::new(), edits: Vec::new() }) as Box<dyn Any>;
        let table = self.tables.entry(TypeId::of::<A>()).or_insert_with(fresh);
        table.downcast_mut().expect("a table is stored under its own type")
    }

    fn told<A: Ask>(&self) -> Option<&Table<A>> {
        self.tables.get(&TypeId::of::<A>())?.downcast_ref()
    }

    fn find<A: Ask>(&self, ask: &A) -> Option<Entity<Slot<A>>> {
        self.told::<A>()?.slots.get(ask)?.upgrade()
    }

    fn slots<A: Ask>(&self) -> Vec<Entity<Slot<A>>> {
        self.told::<A>().map_or_else(Vec::new, |table| table.slots.values().filter_map(WeakEntity::upgrade).collect())
    }

    fn edits<A: Ask>(&self) -> &[Edit<A>] {
        self.told::<A>().map_or(&[], |table| &table.edits)
    }

    fn forget(&mut self, id: EntityId) {
        self.resting.retain(|slot| slot.entity_id() != id);
    }

    fn lay_down(&mut self, slot: AnyEntity) {
        self.forget(slot.entity_id());
        self.resting.push_back(slot);
        if self.resting.len() > MOST_RESTING {
            self.resting.pop_front();
        }
    }

    fn mark(&mut self, id: EntityId, updating: bool) -> bool {
        if updating { self.updating.insert(id) } else { self.updating.remove(&id) }
    }

    fn ask<A: Ask>(&self, ask: &A, rank: Rank) -> (Ticket, oneshot::Receiver<Reply<Answer<A::Got>>>) {
        let (tell, told) = oneshot::channel();
        let (ask, yoru, disk) = (ask.clone(), self.yoru.clone(), self.disk.clone());
        let work = move || fetch(&ask, &yoru, disk.as_deref(), |reply| drop(tell.send(reply)));
        (self.pool.ask(rank, None, work), told)
    }
}

struct Flight<A: Ask> {
    ticket: Ticket,
    again: bool,
    edits: Vec<Edit<A>>,
    _landing: Task<()>,
    _slow: Task<()>,
}

pub struct Slot<A: Ask> {
    ask: A,
    look: Look<A::Got>,
    base: Option<Arc<A::Got>>,
    at: Option<Instant>,
    at_second: i64,
    stale: bool,
    rang: bool,
    saved: Option<i64>,
    turn: usize,
    landed: u32,
    failed: u32,
    fault: Option<Arc<Fault>>,
    flight: Option<Flight<A>>,
    lately: Vec<(Instant, Edit<A>)>,
    watchers: usize,
    held: usize,
    timer: Option<Task<()>>,
}

fn slot<A: Ask>(ask: A, cx: &mut App) -> Entity<Slot<A>> {
    let store = here(cx);
    if let Some(slot) = store.read(cx).find(&ask) {
        return slot;
    }
    let disk = store.read(cx).disk.clone();
    let base = disk.zip(ask.kept()).and_then(|(disk, kept)| disk.read(&kept)).map(Arc::new);
    let slot = cx.new(|cx| {
        cx.subscribe(&store, |slot: &mut Slot<A>, _, word, cx| slot.hear(word, cx)).detach();
        cx.on_release(|slot, cx| slot.released(cx)).detach();
        let mut slot = Slot {
            ask: ask.clone(),
            look: Look::Loading,
            stale: base.is_some(),
            base,
            at: None,
            at_second: 0,
            rang: false,
            saved: None,
            turn: 0,
            landed: 0,
            failed: 0,
            fault: None,
            flight: None,
            lately: Vec::new(),
            watchers: 0,
            held: 0,
            timer: None,
        };
        slot.look = slot.drawn(cx);
        slot
    });
    store.update(cx, |store, _| store.table::<A>().slots.insert(ask, slot.downgrade()));
    slot
}

impl<A: Ask> Slot<A> {
    fn hear(&mut self, word: &Word, cx: &mut Context<Self>) {
        match word {
            _ if self.ask.fed() => {}
            Word::Reach => {}
            Word::Stale(stale) => {
                if self.touched(stale) {
                    self.grow_old(cx);
                }
            }
            Word::Visible => {
                if self.due(cx) {
                    self.refresh(cx);
                }
            }
        }
        self.redraw(cx);
    }

    fn touched(&self, stale: &Stale) -> bool {
        let catalogue_back = self.saved.is_some() && stale.touches(Topic::Person, None);
        match self.ask.topic() {
            Some(topic) => stale.touches(topic, self.ask.show()),
            None => catalogue_back || stale.touches(ONLY_IN_EVERYTHING, None),
        }
    }

    fn grow_old(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        match &mut self.flight {
            Some(flight) => flight.again |= !flight.ticket.waiting(),
            None => self.refresh(cx),
        }
    }

    fn due(&self, cx: &App) -> bool {
        let Some(base) = &self.base else { return true };
        let awake = self.at.map(|at| cx.background_executor().now().saturating_duration_since(at));
        let age = awake.map(|awake| awake.max(Duration::from_secs((now_seconds() - self.at_second).max(0) as u64)));
        self.stale || self.rang || self.fault.is_some() || age.is_none_or(|age| age >= self.ask.fresh(base))
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let hidden = here(cx).read(cx).hidden && self.base.is_some();
        if self.held < self.watchers && !hidden {
            self.go(cx);
        }
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        let store = here(cx);
        if self.ask.fed() {
            return store.read(cx).live.check_now();
        }
        if self.flight.is_some() || store.read(cx).reach != Reach::Fine {
            return;
        }
        self.rang = false;
        let rank = if self.base.is_none() { Rank::First } else { Rank::Later };
        let (ticket, told) = store.read(cx).ask(&self.ask, rank);
        let landing = cx.spawn(async move |slot, cx| {
            let reply = told.await.unwrap_or_else(|_| Err(Fault::words(Trouble::Failed, BROKEN)));
            let _ = slot.update(cx, |slot, cx| slot.land(reply, cx));
        });
        let slow = cx.spawn(async move |slot, cx| {
            loop {
                cx.background_executor().timer(SLOW).await;
                let begun = |slot: &mut Self| slot.flight.as_ref().is_none_or(|flight| flight.ticket.give_seat());
                if slot.update(cx, |slot, _| begun(slot)).unwrap_or(true) {
                    break;
                }
            }
        });
        self.flight = Some(Flight { ticket, again: false, edits: Vec::new(), _landing: landing, _slow: slow });
    }

    fn land(&mut self, reply: Reply<Answer<A::Got>>, cx: &mut Context<Self>) {
        let Some(flight) = self.flight.take() else { return };
        match reply {
            Ok(answer) => {
                self.turn = if answer.refreshing { self.turn + 1 } else { 0 };
                self.saved = answer.saved;
                self.keep(edited(&self.ask, &Arc::new(answer.value), &flight.edits), cx);
            }
            Err(fault) => {
                if cut_off(&fault) {
                    try_again(cx);
                }
                self.turn = 0;
                self.failed += 1;
                self.fault = Some(Arc::new(fault));
            }
        }
        if flight.again || !flight.edits.is_empty() {
            self.stale = true;
            self.refresh(cx);
        }
        if self.watchers > 0 {
            self.arm(cx);
        }
        self.redraw(cx);
    }

    fn keep(&mut self, data: Arc<A::Got>, cx: &App) {
        if self.base.as_ref().is_none_or(|base| *base != data) {
            self.base = Some(data);
        }
        (self.at, self.at_second) = (Some(cx.background_executor().now()), now_seconds());
        self.landed += 1;
        self.failed = 0;
        self.stale = false;
        self.rang = false;
        self.fault = None;
    }

    fn put(&mut self, data: Arc<A::Got>, begun: Option<Instant>, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let newer = |at: Instant| begun.is_none_or(|begun| at >= begun);
        self.lately.retain(|(at, _)| newer(*at) && now.saturating_duration_since(*at) < FED_EDIT);
        let edits: Vec<_> = self.lately.iter().map(|(_, edit)| edit.clone()).collect();
        self.keep(edited(&self.ask, &data, &edits), cx);
        self.redraw(cx);
    }

    fn lose(&mut self, fault: Fault, cx: &mut Context<Self>) {
        self.failed += 1;
        self.fault = Some(Arc::new(fault));
        self.redraw(cx);
    }

    fn bake(&mut self, edit: &Edit<A>, cx: &App) {
        if let Some(base) = &self.base {
            self.base = Some(edited(&self.ask, base, std::slice::from_ref(edit)));
        }
        if let Some(flight) = &mut self.flight {
            flight.edits.push(edit.clone());
        }
        if self.ask.fed() {
            self.lately.push((cx.background_executor().now(), edit.clone()));
        }
    }

    fn arm(&mut self, cx: &mut Context<Self>) {
        let moment = Moment { now: now_seconds(), landed: self.landed, failed: self.failed };
        let behind = (self.turn > 0).then(|| freshness::refreshing(self.turn - 1));
        let lost = self.fault.as_ref().is_some_and(|fault| fault.away());
        let back = lost.then(|| freshness::again(self.failed.saturating_sub(1), false));
        let next = behind.into_iter().chain(back).chain(self.ask.again(self.base.as_deref(), &moment)).min();
        self.timer = next.map(|next| self.after(next, Self::ring, cx));
    }

    fn after(&self, wait: Duration, then: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>) -> Task<()> {
        let wait = cx.background_executor().timer(wait);
        cx.spawn(async move |slot, cx| {
            wait.await;
            let _ = slot.update(cx, then);
        })
    }

    fn ring(&mut self, cx: &mut Context<Self>) {
        self.rang = true;
        self.refresh(cx);
    }

    fn enter(&mut self, cx: &mut Context<Self>) {
        self.watchers += 1;
        if self.ask.fed() {
            return self.wanted(cx);
        }
        let id = cx.entity_id();
        here(cx).update(cx, |store, _| store.forget(id));
        if self.base.is_none() {
            self.fault = None;
        }
        self.arm_if_shown(cx);
        if self.due(cx) {
            self.refresh(cx);
        }
        self.redraw(cx);
    }

    fn arm_if_shown(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        if self.at.is_some() || self.fault.is_some() {
            self.arm(cx);
        }
    }

    fn wanted(&self, cx: &Context<Self>) {
        let store = here(cx);
        let store = store.read(cx);
        let ours = store.find(&self.ask).is_some_and(|slot| slot.entity_id() == cx.entity_id());
        if ours && self.ask.topic() == Some(Topic::Downloads) {
            store.live.set_downloads(self.watchers > 0);
        }
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        self.watchers = self.watchers.saturating_sub(1);
        if self.ask.fed() {
            return self.wanted(cx);
        }
        if self.watchers > 0 {
            return;
        }
        if self.flight.as_ref().is_some_and(|flight| flight.ticket.cancel()) {
            self.flight = None;
        }
        let left = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = left.update(cx, |slot, _| slot.give_seat());
        });
        let rest = if self.flight.is_some() { self.ask.rest().max(LANDING) } else { self.ask.rest() };
        self.timer = Some(self.after(rest, Self::forgotten, cx));
        let slot = cx.entity();
        here(cx).update(cx, |store, cx| {
            if store.mark(slot.entity_id(), false) {
                cx.notify();
            }
            store.lay_down(slot.into_any());
        });
    }

    fn give_seat(&self) {
        if let Some(flight) = self.flight.as_ref().filter(|_| self.watchers == 0) {
            flight.ticket.give_seat();
        }
    }

    fn forgotten(&mut self, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        here(cx).update(cx, |store, _| store.forget(id));
    }

    fn released(&mut self, cx: &mut App) {
        here(cx).update(cx, |store, _| {
            let slots = &mut store.table::<A>().slots;
            if slots.get(&self.ask).is_some_and(|slot| slot.upgrade().is_none()) {
                slots.remove(&self.ask);
            }
        });
    }

    fn drawn(&self, cx: &App) -> Look<A::Got> {
        let store = here(cx);
        let store = store.read(cx);
        let trouble = match &store.reach {
            Reach::Fine => self.fault.clone().map(Why::Failed),
            Reach::Shut(fault) => Some(Why::Failed(Arc::new(fault.clone()))),
            Reach::Away => Some(Why::Away),
        };
        let Some(base) = &self.base else {
            return match trouble {
                None => Look::Loading,
                Some(Why::Failed(fault)) => Look::Failed(fault),
                Some(_) => Look::Away,
            };
        };
        let data = edited(&self.ask, base, store.edits::<A>());
        let behind = (1..=REFRESH_TURNS).contains(&self.turn) || (self.stale && self.flight.is_some());
        let why = trouble.or(self.saved.map(Why::Saved)).or(behind.then_some(Why::Updating));
        match why {
            Some(why) => Look::Old(data, why),
            None => Look::Shown(data),
        }
    }

    fn redraw(&mut self, cx: &mut Context<Self>) {
        let next = self.drawn(cx);
        if !next.same(&self.look) {
            self.look = next;
            cx.notify();
        }
        let updating = self.watchers > 0 && matches!(self.look, Look::Old(_, Why::Updating));
        let id = cx.entity_id();
        here(cx).update(cx, |store, cx| {
            if store.mark(id, updating) {
                cx.notify();
            }
        });
    }

    fn again(&mut self, cx: &mut Context<Self>) {
        if here(cx).read(cx).reach != Reach::Fine {
            crate::start::wake_phone(cx);
            return try_again(cx);
        }
        self.fault = None;
        self.stale = true;
        self.go(cx);
        self.redraw(cx);
    }

    fn hold(&mut self, on: bool, cx: &mut Context<Self>) {
        self.held = if on { self.held + 1 } else { self.held.saturating_sub(1) };
        if self.held < self.watchers && self.due(cx) {
            self.refresh(cx);
        }
        self.redraw(cx);
    }
}

struct Seat {
    holds: bool,
}

pub struct Watch<A: Ask> {
    slot: Entity<Slot<A>>,
    seat: Entity<Seat>,
    before: Option<Arc<A::Got>>,
    _ear: Subscription,
}

pub fn watch<A: Ask, V: 'static>(ask: A, cx: &mut Context<V>) -> Watch<A> {
    let slot = slot(ask, cx);
    let ear = cx.observe(&slot, |_, _, cx| cx.notify());
    let seat = cx.new(|_| Seat { holds: false });
    slot.update(cx, |slot, cx| slot.enter(cx));
    let left = slot.clone();
    let app: &mut App = cx;
    app.observe_release(&seat, move |seat, cx| {
        left.update(cx, |slot, cx| {
            if seat.holds {
                slot.held = slot.held.saturating_sub(1);
            }
            slot.leave(cx);
        });
    })
    .detach();
    Watch { slot, seat, before: None, _ear: ear }
}

impl<A: Ask> Watch<A> {
    pub fn look(&self, cx: &App) -> Look<A::Got> {
        match (&self.slot.read(cx).look, &self.before) {
            (Look::Loading, Some(before)) => Look::Old(before.clone(), Why::Before),
            (look, _) => look.clone(),
        }
    }

    pub fn data(&self, cx: &App) -> Option<Arc<A::Got>> {
        self.look(cx).data().cloned()
    }

    pub fn ask<'a>(&self, cx: &'a App) -> &'a A {
        &self.slot.read(cx).ask
    }

    pub fn slot(&self) -> &Entity<Slot<A>> {
        &self.slot
    }

    pub fn turn<V: 'static>(&mut self, ask: A, cx: &mut Context<V>) {
        if *self.ask(cx) == ask {
            return;
        }
        let before = self.data(cx);
        *self = watch(ask, cx);
        self.before = before;
        cx.notify();
    }

    pub fn again(&self, cx: &mut App) {
        self.slot.update(cx, |slot, cx| slot.again(cx));
    }

    pub fn hold(&self, on: bool, cx: &mut App) {
        let held = self.seat.update(cx, |seat, _| std::mem::replace(&mut seat.holds, on));
        if held != on {
            self.slot.update(cx, |slot, cx| slot.hold(on, cx));
        }
    }
}

trait Touch {
    fn begin(&self, id: u64, cx: &mut App);
    fn settle(&self, id: u64, done: bool, cx: &mut App);
}

struct Showing<A: Ask>(Rc<dyn Fn(&A, &mut A::Got)>);

fn redraw_all<A: Ask>(cx: &mut App) {
    for slot in here(cx).read(cx).slots::<A>() {
        slot.update(cx, |slot, cx| slot.redraw(cx));
    }
}

impl<A: Ask> Touch for Showing<A> {
    fn begin(&self, id: u64, cx: &mut App) {
        let edit = Edit { id, apply: self.0.clone() };
        here(cx).update(cx, |store, _| store.table::<A>().edits.push(edit));
        redraw_all::<A>(cx);
    }

    fn settle(&self, id: u64, done: bool, cx: &mut App) {
        if done {
            let edit = Edit { id, apply: self.0.clone() };
            for slot in here(cx).read(cx).slots::<A>() {
                slot.update(cx, |slot, cx| slot.bake(&edit, cx));
            }
        }
        here(cx).update(cx, |store, _| store.table::<A>().edits.retain(|edit| edit.id != id));
        redraw_all::<A>(cx);
    }
}

type Run<T> = Arc<dyn Fn(&Client) -> Reply<T> + Send + Sync>;

pub struct Change<T> {
    run: Run<T>,
    touches: Vec<Rc<dyn Touch>>,
    line: Option<&'static str>,
    stale: Stale,
    failed: String,
    then: Option<Rc<dyn Fn(&T, &mut App)>>,
    otherwise: Option<Rc<dyn Fn(&Fault, &mut App)>>,
}

impl<T> Clone for Change<T> {
    fn clone(&self) -> Self {
        Self {
            run: self.run.clone(),
            touches: self.touches.clone(),
            line: self.line,
            stale: self.stale.clone(),
            failed: self.failed.clone(),
            then: self.then.clone(),
            otherwise: self.otherwise.clone(),
        }
    }
}

pub struct Begun<T> {
    id: u64,
    change: Change<T>,
}

impl<T: Send + 'static> Change<T> {
    pub fn new(run: impl Fn(&Client) -> Reply<T> + Send + Sync + 'static) -> Self {
        Self {
            run: Arc::new(run),
            touches: Vec::new(),
            line: None,
            stale: Stale::default(),
            failed: String::new(),
            then: None,
            otherwise: None,
        }
    }

    pub fn show<A: Ask>(mut self, apply: impl Fn(&A, &mut A::Got) + 'static) -> Self {
        self.touches.push(Rc::new(Showing(Rc::new(apply))));
        self
    }

    pub fn in_line(mut self, line: &'static str) -> Self {
        self.line = Some(line);
        self
    }

    pub fn makes_old(mut self, stale: Stale) -> Self {
        self.stale = self.stale.and(stale);
        self
    }

    pub fn failing(mut self, words: impl Into<String>) -> Self {
        self.failed = words.into();
        self
    }

    pub fn then(mut self, then: impl Fn(&T, &mut App) + 'static) -> Self {
        self.then = Some(Rc::new(then));
        self
    }

    pub fn otherwise(mut self, otherwise: impl Fn(&Fault, &mut App) + 'static) -> Self {
        self.otherwise = Some(Rc::new(otherwise));
        self
    }

    pub fn words_for(&self, fault: &Fault) -> String {
        if self.failed.is_empty() { fault.words.clone() } else { format!("{}: {}", self.failed, fault.words) }
    }

    pub fn begin(self, cx: &mut App) -> Begun<T> {
        let id = here(cx).update(cx, |store, _| {
            store.changes += 1;
            store.changes
        });
        self.touches.iter().for_each(|touch| touch.begin(id, cx));
        Begun { id, change: self }
    }

    pub fn send(self, cx: &mut App) {
        self.begin(cx).send(cx);
    }
}

impl<T: Send + 'static> Begun<T> {
    pub fn take_back(self, cx: &mut App) {
        self.settle(false, cx);
    }

    pub fn send(self, cx: &mut App) {
        let (tell, told) = oneshot::channel();
        let run = self.change.run.clone();
        let line = self.change.line;
        here(cx).update(cx, |store, _| {
            let yoru = store.yoru.clone();
            store.pool.ask(Rank::Change, line, move || drop(tell.send(run(&yoru))));
            if let Some(line) = line {
                store.lines.entry(line).or_default().0 += 1;
            }
        });
        cx.spawn(async move |cx| {
            let reply = told.await.unwrap_or_else(|_| Err(Fault::words(Trouble::Failed, "That did not work.")));
            cx.update(|cx| self.answered(reply, cx));
        })
        .detach();
    }

    fn settle(&self, done: bool, cx: &mut App) {
        self.change.touches.iter().for_each(|touch| touch.settle(self.id, done, cx));
    }

    fn answered(self, reply: Reply<T>, cx: &mut App) {
        self.settle(reply.is_ok(), cx);
        match (&reply, &self.change.then, &self.change.otherwise) {
            (Ok(got), Some(then), _) => then(got, cx),
            (Ok(_), None, _) => {}
            (Err(fault), _, Some(otherwise)) => otherwise(fault, cx),
            (Err(fault), _, None) => {
                undo::warn(self.change.words_for(fault), None, cx);
            }
        }
        if reply.is_err_and(|fault| cut_off(&fault)) {
            try_again(cx);
        }
        let stale = here(cx).update(cx, |store, _| store.step_out(self.change.line, self.change.stale.clone()));
        make_old(stale, cx);
    }
}

impl Store {
    fn step_out(&mut self, line: Option<&'static str>, stale: Stale) -> Stale {
        let Some(line) = line else { return stale };
        let Some((left, gathered)) = self.lines.get_mut(line) else { return stale };
        *left -= 1;
        *gathered = std::mem::take(gathered).and(stale);
        if *left > 0 {
            return Stale::default();
        }
        self.lines.remove(line).map(|(_, stale)| stale).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::mpsc::channel;

    use gpui::TestAppContext;

    use super::*;
    use crate::server::Place;
    use crate::state::fetching::ShowPage;

    struct Page(Vec<Watch<ShowPage>>);

    #[test]
    fn a_signed_out_phone_is_told_what_to_do() {
        let shut = |status, body: &str| Reach::Shut(Fault::answered(status, body.as_bytes()));
        let words = |reach| match reach {
            Reach::Shut(fault) => fault.words,
            _ => String::new(),
        };
        let signed_out = shut(401, r#"{"error":"invalid or missing token"}"#);
        assert_eq!(words(in_plain_words(signed_out.clone(), true)), SIGNED_OUT_PAGE);
        assert_eq!(in_plain_words(signed_out.clone(), false), signed_out);
        let waits = shut(403, r#"{"error":"Waiting for the PC","approval":"pending"}"#);
        assert_eq!(in_plain_words(waits.clone(), true), waits);
        assert_eq!(in_plain_words(Reach::Away, true), Reach::Away);
    }

    #[gpui_kit::test]
    fn slow_answers_do_not_hold_up_what_is_asked_next(cx: &mut TestAppContext) {
        const USUAL: Duration = Duration::from_millis(200);
        let silent = TcpListener::bind("127.0.0.1:0").unwrap();
        let place = Place::at(&format!("http://{}", silent.local_addr().unwrap()));
        let (tell, asked) = channel();
        std::thread::spawn(move || {
            let mut open = Vec::new();
            for caller in silent.incoming().flatten() {
                let mut line = String::new();
                let _ = BufReader::new(&caller).read_line(&mut line);
                open.push(caller);
                if line.contains("/api/anime/") && tell.send(line).is_err() {
                    break;
                }
            }
        });
        cx.executor().allow_parking();
        cx.update(|cx| start(Client::new(place), None, cx));
        let page = cx.new(|cx| Page((1..=30).map(|show| watch(ShowPage(show), cx)).collect()));
        cx.run_until_parked();
        for turn in 1..=5 {
            for _ in 0..6 {
                asked.recv_timeout(Duration::from_secs(5)).unwrap();
            }
            assert!(turn > 1 || asked.recv_timeout(USUAL).is_err());
            cx.executor().advance_clock(SLOW);
            cx.run_until_parked();
        }
        page.read_with(cx, |page, cx| assert!(page.0.iter().all(|show| show.data(cx).is_none())));
    }
}
