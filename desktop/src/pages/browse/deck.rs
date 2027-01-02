use std::collections::HashSet;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::channel::oneshot;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, DispatchPhase, Div, Entity, FocusHandle, Focusable, Global, HitboxBehavior, KeyDownEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollDelta, ScrollEvent,
    ScrollHandle, ScrollSource, SharedString, Task, TouchPhase, Window, canvas, div, linear_color_stop,
    linear_gradient, px,
};
use gpui_kit::TestSupportExt as _;

use crate::actions::{self, Action, Show, Thing, clock};
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::button::{Button, button, icon_button, spinner};
use crate::parts::card::{Tone, badge};
use crate::parts::controls::{FLOATS, segments};
use crate::parts::empty::empty;
use crate::parts::icon;
use crate::parts::layers::{self, At};
use crate::parts::touch::{Touch, Toucher};
use crate::player::trailer::{Clip, plays_here};
use crate::rules::deck::{
    HEAD, PILE, Pages, Source, Table, Thrown, dealt, peek, planned, shuffle, table, thrown, told, turned,
};
use crate::rules::library::status_label;
use crate::rules::search::{PER_PAGE, Query};
use crate::rules::show::{Hover, trailers};
use crate::server::browse::{Card, Wanted};
use crate::server::shows::ListStatus;
use crate::server::{Client, Reply};
use crate::state::fetching::ShowPage;
use crate::state::places::{Place, Watch as Playing};
use crate::state::store::{self, Watch, watch};
use crate::state::undo;

const MIDDLE: &str = "deck-card";
const LIGHT: f32 = 0.42;
const SCENE: f32 = 0.66;
const LEFT: [&str; PILE] = ["deck-left", "deck-left-2", "deck-left-3", "deck-left-4"];
const RIGHT: [&str; PILE + 1] = ["deck-right", "deck-right-2", "deck-right-3", "deck-right-4", "deck-right-5"];
const DIM: f32 = 0.4;
const DIM_BACK: f32 = 0.1;
const DEEPER: f32 = 0.1;
const TURN: Duration = Duration::from_millis(560);
const RESTS: Duration = Duration::from_millis(450);
const QUIET: Duration = Duration::from_millis(160);
const WHEEL: f32 = 60.;
const LOW: usize = 6;
const AT_ONCE: usize = 8;
const COVERS: usize = 3;
const ROUND: f32 = 24.;
const INSET: f32 = 18.;
const SHIFT: f32 = 12.;
const DROP: f32 = 36.;
const TITLED: f32 = 800.;
const BRIEF: f32 = 480.;
const SHORT_NAMES: f32 = 350.;

#[derive(Default)]
struct Kept(Option<Entity<Deck>>);

impl Global for Kept {}

#[derive(Clone, Copy)]
struct Turn {
    card: Option<usize>,
    under: usize,
    side: f32,
    out: bool,
    from: f32,
    since: Instant,
}

#[derive(Clone, Copy)]
struct Pull {
    start: Point<Pixels>,
    across: f32,
    before: (f32, Instant),
    speed: f32,
}

#[derive(Clone, Copy)]
enum Swipe {
    Waits,
    Goes(Point<Pixels>),
}

#[derive(Default)]
struct Wheel {
    sum: f32,
    last: Option<Instant>,
    spent: bool,
}

#[derive(Default)]
struct Dealt {
    cards: Vec<Card>,
    rest: Vec<i64>,
    pages: Pages,
    more: bool,
}

#[derive(Clone, Copy)]
struct Seat {
    across: f32,
    down: f32,
    depth: f32,
    flip: f32,
    seen: f32,
}

pub struct Deck {
    focus: FocusHandle,
    query: Query,
    source: Source,
    cards: Vec<Card>,
    at: usize,
    seen: HashSet<i64>,
    rest: Vec<i64>,
    pages: Pages,
    refused: Option<i64>,
    begun: bool,
    more: bool,
    stays: bool,
    fault: Option<SharedString>,
    dealing: Option<Task<()>>,
    turn: Option<Turn>,
    pull: Option<Pull>,
    back: Option<(f32, Instant)>,
    wheel: Wheel,
    toucher: Toucher,
    swipe: Option<Swipe>,
    words: ScrollHandle,
    page: Option<Watch<ShowPage>>,
    resting: Option<Task<()>>,
}

fn seed() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (since.as_nanos() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
}

fn art_room(table: Table) -> (f32, f32) {
    match table.beside {
        true => (table.poster(), table.tall),
        false if table.tall < BRIEF => (table.wide, table.tall * 0.35),
        false => (table.wide, (table.tall * 0.4).min(300.)),
    }
}

fn poster_room(table: Table) -> (f32, f32) {
    let (wide, tall) = art_room(table);
    if table.beside { (wide, tall) } else { ((tall - 32.) * 2. / 3., tall - 32.) }
}

fn cover_of(card: &Card) -> Option<SharedString> {
    card.cover_large.clone().or_else(|| card.cover.clone()).map(SharedString::from)
}

fn wide_art(card: &Card) -> Option<SharedString> {
    card.banner.clone().filter(|url| !url.is_empty()).map(SharedString::from)
}

fn settled(since: Instant) -> f32 {
    let part = (since.elapsed().as_secs_f32() / TURN.as_secs_f32()).min(1.);
    1. - (1. - part).powf(2.4)
}

fn any(yoru: &Client, wanted: &Wanted, seen: &HashSet<i64>, mut pages: Pages, seed: u64) -> Reply<Dealt> {
    let mut found = Vec::new();
    let mut turn = seed >> 20;
    while found.is_empty()
        && let Some(page) = pages.pick(turn)
    {
        let told = yoru.browse(wanted, page, PER_PAGE)?.value;
        pages.note(page, told.items.is_empty(), told.has_more);
        let (now, others) = dealt(told.items, seen, wanted, seed);
        found = now;
        pages.others.extend(others);
        turn = turn.wrapping_add(7919);
    }
    if found.is_empty() {
        found = std::mem::take(&mut pages.others);
        found.retain(|card| !seen.contains(&card.id));
    }
    let more = pages.pick(0).is_some() || !pages.others.is_empty();
    Ok(Dealt { more, cards: found, pages, rest: Vec::new() })
}

fn from_plan(yoru: &Client, held: (Vec<i64>, bool), seen: &HashSet<i64>, seed: u64) -> Reply<Dealt> {
    let (rest, begun) = held;
    let mut rest = if begun { rest } else { planned(&yoru.every_show()?, seed) };
    rest.retain(|id| !seen.contains(id));
    let mut cards = Vec::new();
    let mut fault = None;
    while cards.is_empty() && !rest.is_empty() {
        let some: Vec<i64> = rest.drain(..rest.len().min(AT_ONCE)).collect();
        for (at, id) in some.iter().enumerate() {
            match yoru.card(*id) {
                Ok(card) => cards.push(card.value),
                Err(why) if why.away() && cards.is_empty() => return Err(why),
                Err(why) if why.away() => {
                    rest.extend_from_slice(&some[at..]);
                    return Ok(Dealt { cards, rest, more: true, ..Dealt::default() });
                }
                Err(why) => fault = Some(why),
            }
        }
    }
    match fault {
        Some(fault) if cards.is_empty() => Err(fault),
        _ => Ok(Dealt { cards, more: !rest.is_empty(), rest, ..Dealt::default() }),
    }
}

fn deal(
    yoru: &Client,
    source: Source,
    wanted: &Wanted,
    seen: &HashSet<i64>,
    held: (Vec<i64>, bool),
    pages: Pages,
) -> Reply<Dealt> {
    let seed = seed();
    match source {
        Source::Any => any(yoru, wanted, seen, pages.clone(), seed).or_else(|fault| {
            let narrow = !wanted.tags.is_empty() || !wanted.statuses.is_empty() || !wanted.season.is_empty();
            if narrow || wanted.studio > 0 || wanted.formats.len() > 1 {
                return Err(fault);
            }
            let format = wanted.formats.first().cloned().unwrap_or_default();
            let id = match yoru.random(&wanted.genres, &format, wanted.year) {
                Ok(page) if !seen.contains(&page.id) => page.id,
                _ => return Err(fault),
            };
            Ok(Dealt { cards: vec![yoru.card(id)?.value], rest: Vec::new(), pages, more: true })
        }),
        Source::ForYou => {
            let mut cards = yoru.picked_for_you()?.value;
            cards.retain(|card| !seen.contains(&card.id));
            shuffle(&mut cards, seed);
            Ok(Dealt { cards, ..Dealt::default() })
        }
        Source::Plan => from_plan(yoru, held, seen, seed),
    }
}

pub fn open(query: &Query, window: &mut Window, cx: &mut App) {
    let wanted = Query { page: 0, ..query.with_text("") };
    let kept = cx.default_global::<Kept>().0.clone().filter(|deck| deck.read(cx).query == wanted);
    let deck = match kept {
        Some(deck) => {
            deck.update(cx, Deck::come_back);
            deck
        }
        None => {
            let deck = cx.new(|cx| Deck::new(wanted, cx));
            cx.default_global::<Kept>().0 = Some(deck.clone());
            deck
        }
    };
    layers::stage("Surprise me", deck, window, cx);
}

impl Focusable for Deck {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Deck {
    fn new(query: Query, cx: &mut Context<Self>) -> Self {
        let mut deck = Self::bare(query, cx);
        deck.refill(cx);
        deck
    }

    fn bare(query: Query, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            query,
            source: Source::Any,
            cards: Vec::new(),
            at: 0,
            seen: HashSet::new(),
            rest: Vec::new(),
            pages: Pages::default(),
            refused: None,
            begun: false,
            more: true,
            stays: false,
            fault: None,
            dealing: None,
            turn: None,
            pull: None,
            back: None,
            wheel: Wheel::default(),
            toucher: Toucher::default(),
            swipe: None,
            words: ScrollHandle::new(),
            page: None,
            resting: None,
        }
    }

    fn come_back(&mut self, cx: &mut Context<Self>) {
        (self.turn, self.pull, self.back) = (None, None, None);
        self.drop_refused();
        if self.cards.is_empty() {
            return self.choose(self.source, cx);
        }
        if !std::mem::take(&mut self.stays) {
            self.next(false, 0., cx);
        }
        cx.notify();
    }

    fn choose(&mut self, source: Source, cx: &mut Context<Self>) {
        (self.source, self.at) = (source, 0);
        (self.turn, self.pull, self.back, self.fault) = (None, None, None, None);
        (self.begun, self.more) = (false, true);
        (self.page, self.resting, self.dealing) = (None, None, None);
        (self.pages, self.refused) = (Pages::default(), None);
        self.cards.clear();
        self.seen.clear();
        self.rest.clear();
        self.refill(cx);
        cx.notify();
    }

    fn drop_refused(&mut self) {
        let gone = self.refused.take().and_then(|id| self.cards.iter().position(|card| card.id == id));
        let Some(gone) = gone else { return };
        self.cards.remove(gone);
        if self.at > gone || self.at >= self.cards.len() {
            self.at = self.at.saturating_sub(1);
        }
        self.turn = None;
    }

    fn refill(&mut self, cx: &mut Context<Self>) {
        if self.dealing.is_some() || !self.more || self.cards.len() > self.at + LOW {
            return;
        }
        let yoru = store::here(cx).read(cx).yoru().clone();
        let (source, wanted, seen) = (self.source, self.query.for_grid(), self.seen.clone());
        let (held, pages) = ((std::mem::take(&mut self.rest), self.begun), self.pages.clone());
        let (tell, told) = oneshot::channel();
        let work = move || drop(tell.send(deal(&yoru, source, &wanted, &seen, held, pages)));
        if let Err(error) = std::thread::Builder::new().name("deck".into()).spawn(work) {
            eprintln!("no thread for the deck: {error}");
        }
        self.fault = None;
        self.dealing = Some(cx.spawn(async move |deck, cx| {
            let answer = told.await;
            deck.update(cx, |deck, cx| {
                deck.dealing = None;
                deck.begun = false;
                match answer {
                    Ok(Ok(dealt)) => deck.take(dealt, cx),
                    Ok(Err(fault)) => deck.fault = Some(fault.words.into()),
                    Err(_) => deck.fault = Some("Something went wrong. Try again.".into()),
                }
                deck.say_why_it_stops(cx);
                cx.notify();
            })
            .ok();
        }));
    }

    fn say_why_it_stops(&self, cx: &mut Context<Self>) {
        let Some(fault) = self.fault.clone().filter(|_| !self.cards.is_empty() && self.after().is_none()) else {
            return;
        };
        let deck = cx.weak_entity();
        let again = move |cx: &mut App| {
            deck.update(cx, |deck, cx| deck.refill(cx)).ok();
        };
        undo::warn(format!("Couldn't get more cards: {fault}"), Some(Box::new(again)), cx);
    }

    fn take(&mut self, dealt: Dealt, cx: &mut Context<Self>) {
        let first = self.cards.is_empty();
        (self.begun, self.more, self.rest, self.pages) = (true, dealt.more, dealt.rest, dealt.pages);
        for card in dealt.cards {
            if self.seen.insert(card.id) {
                self.cards.push(card);
            }
        }
        if first && !self.cards.is_empty() {
            self.turn = Some(Turn { card: None, under: 0, side: 0., out: true, from: 0., since: Instant::now() });
            self.rest_here(cx);
        }
        self.refill(cx);
    }

    fn card(&self) -> Option<&Card> {
        self.cards.get(self.at)
    }

    fn rest_here(&mut self, cx: &mut Context<Self>) {
        self.page = None;
        self.words.set_offset(Point::default());
        let Some(id) = self.card().map(|card| card.id) else { return };
        self.resting = Some(cx.spawn(async move |deck, cx| {
            cx.background_executor().timer(RESTS).await;
            deck.update(cx, |deck, cx| {
                deck.page = Some(watch(ShowPage(id), cx));
                cx.notify();
            })
            .ok();
        }));
    }

    fn after(&self) -> Option<usize> {
        match self.at + 1 {
            next if next < self.cards.len() => Some(next),
            _ if !self.more && self.cards.len() > 1 => Some(0),
            _ => None,
        }
    }

    fn next(&mut self, right: bool, from: f32, cx: &mut Context<Self>) {
        self.drop_refused();
        self.refill(cx);
        let Some(next) = self.after() else {
            self.back = (from != 0.).then(|| (from, Instant::now()));
            return cx.notify();
        };
        let side = if right { 1. } else { -1. };
        self.turn = Some(Turn { card: Some(self.at), under: next, side, out: true, from, since: Instant::now() });
        self.at = next;
        self.refill(cx);
        self.rest_here(cx);
        cx.notify();
    }

    fn before(&mut self, from: f32, cx: &mut Context<Self>) {
        self.drop_refused();
        if self.at == 0 {
            self.back = (from != 0.).then(|| (from, Instant::now()));
            return cx.notify();
        }
        let under = self.at;
        self.at -= 1;
        self.turn = Some(Turn { card: Some(self.at), under, side: -1., out: false, from, since: Instant::now() });
        self.rest_here(cx);
        cx.notify();
    }

    fn hold(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.card().is_none() {
            return;
        }
        (self.turn, self.back) = (None, None);
        self.drop_refused();
        self.pull = Some(Pull { start: at, across: 0., before: (0., Instant::now()), speed: 0. });
        cx.notify();
    }

    fn drag(&mut self, at: Point<Pixels>, one: f32, cx: &mut Context<Self>) {
        let Some(pull) = &mut self.pull else { return };
        let across = f32::from(at.x - pull.start.x) / one;
        let (was, since) = pull.before;
        let passed = since.elapsed().as_secs_f32() * 1000.;
        if passed >= 8. {
            pull.speed = (across - was) / passed;
            pull.before = (across, Instant::now());
        }
        pull.across = across;
        cx.notify();
    }

    fn let_go(&mut self, lost: bool, cx: &mut Context<Self>) {
        let Some(pull) = self.pull.take() else { return };
        let still = pull.before.1.elapsed() > Duration::from_millis(90);
        let speed = if still { 0. } else { pull.speed };
        match thrown(pull.across, speed, self.at > 0) {
            Thrown::Next(right) if !lost => self.next(right, pull.across, cx),
            Thrown::Back if !lost => self.before(pull.across, cx),
            _ => self.back = Some((pull.across, Instant::now())),
        }
        cx.notify();
    }

    fn wheeled(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        if event.source == ScrollSource::Touch {
            return;
        }
        let (across, notches) = match event.delta {
            ScrollDelta::Pixels(by) if by.x.abs() > by.y.abs() => (f32::from(by.x), false),
            ScrollDelta::Pixels(_) => return,
            ScrollDelta::Lines(by) if by.x != 0. => (by.x, true),
            ScrollDelta::Lines(by) => (by.y, true),
            ScrollDelta::Pages(by) => (if by.x != 0. { by.x } else { by.y }, true),
        };
        cx.stop_propagation();
        let fresh = self.wheel.last.is_none_or(|last| last.elapsed() > QUIET);
        self.wheel.last = Some(Instant::now());
        if fresh {
            (self.wheel.sum, self.wheel.spent) = (0., false);
        }
        self.wheel.sum += if notches { across * WHEEL } else { across };
        if self.wheel.spent || self.wheel.sum.abs() < WHEEL {
            return;
        }
        self.wheel.spent = true;
        if self.wheel.sum < 0. { self.next(false, 0., cx) } else { self.before(0., cx) }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "right" | "down" => self.next(false, 0., cx),
            "left" | "up" | "backspace" => self.before(0., cx),
            "enter" if self.focus.is_focused(window) => self.play(window, cx),
            "p" => self.play(window, cx),
            "l" => self.list(None, window, cx),
            "d" => self.details(window, cx),
            "t" => self.trailer(window, cx),
            "n" => self.not_for_me(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn show(&self, cx: &App) -> Option<Show> {
        self.card().map(|card| Show::from(card).now(cx))
    }

    fn next_episode(&self, cx: &App) -> Option<(i64, String)> {
        Hover::of(&self.fresh(self.card()?, cx), None, false, &clock()).play
    }

    fn fresh(&self, card: &Card, cx: &App) -> Card {
        let show = Show::from(card).now(cx);
        Card { progress: show.progress, list_status: show.status, ..card.clone() }
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stays = true;
        layers::close(window, cx);
    }

    fn play(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, (episode, _))) = self.card().map(|card| card.id).zip(self.next_episode(cx)) else {
            return self.details(window, cx);
        };
        self.leave(window, cx);
        window.defer(cx, move |window, cx| nav::play(Playing::new(id, episode), window, cx));
    }

    fn details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.card().map(|card| card.id) else { return };
        self.leave(window, cx);
        window.defer(cx, move |window, cx| {
            nav::open(Place::Show(id), window, cx);
        });
    }

    fn videos(&self, cx: &App) -> Vec<String> {
        let page = self.page.as_ref().and_then(|page| page.data(cx));
        page.map(|page| trailers(&page.facts, None).into_iter().map(String::from).collect()).unwrap_or_default()
    }

    fn trailer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids = self.videos(cx);
        let (Some(first), Some(title)) = (ids.first(), self.card().map(|card| card.title.clone())) else { return };
        if !plays_here() {
            return cx.open_url(&format!("https://www.youtube.com/watch?v={first}"));
        }
        self.leave(window, cx);
        window.defer(cx, move |window, cx| nav::trailer(Some(Clip { title: title.into(), ids }), window, cx));
    }

    fn list(&mut self, at: Option<At>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(show) = self.show(cx) else { return };
        match show.status {
            None => actions::pick_status(&show, ListStatus::Planning, window, cx),
            Some(_) => {
                let at = at.unwrap_or_else(|| At::Point(window.mouse_position()));
                actions::list_panel(&show, at, actions::Focus::Status, window, cx);
            }
        }
        cx.notify();
    }

    fn not_for_me(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(show) = self.show(cx).filter(|show| show.status.is_none()) else {
            return self.next(false, 0., cx);
        };
        self.drop_refused();
        if self.after().is_some() {
            self.next(false, 0., cx);
            self.refused = Some(show.id);
        } else {
            self.refused = Some(show.id);
            self.drop_refused();
            self.refill(cx);
            self.rest_here(cx);
        }
        cx.notify();
        window.defer(cx, move |window, cx| {
            actions::run(Action::NotInterested, &Thing::Show(show.suggested()), window, cx);
        });
    }

    fn lights(&self, look: &Look) -> Div {
        let ground = div().absolute().inset_0().bg(look.page);
        if look.plain {
            return ground;
        }
        let part = self.turn.map_or(1., |turn| settled(turn.since));
        let other = self.turn.and_then(|turn| if turn.out { turn.card } else { Some(turn.under) });
        let light = |at: usize, seen: f32| {
            let card = self.cards.get(at)?;
            let under = picture(cover_of(card)).soft().absolute().inset_0();
            let over = wide_art(card).map(|art| picture(art).soft().absolute().inset_0());
            Some(div().absolute().inset_0().opacity(LIGHT * seen).child(under).children(over))
        };
        let shade = linear_gradient(
            180.,
            linear_color_stop(look.page.opacity(0.15), 0.),
            linear_color_stop(look.page.opacity(0.9), 1.),
        );
        ground
            .children(other.and_then(|at| light(at, 1. - part)))
            .children(light(self.at, part))
            .child(div().absolute().inset_0().bg(shade))
    }

    fn scene(card: &Card, table: Table, look: &Look) -> Div {
        let (wide, tall) = (table.wide - table.poster(), table.tall * SCENE);
        let colour = card.color.clone().map(SharedString::from);
        let art = match wide_art(card) {
            Some(url) => picture(url).colour(colour).made_for(px(wide), px(tall)),
            None => picture(cover_of(card)).soft(),
        };
        let veil = look.float.opacity(if table.low { 0.78 } else { 0.3 });
        let fade = linear_gradient(180., linear_color_stop(veil, 0.), linear_color_stop(look.float, 1.));
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(u(tall))
            .child(art.absolute().inset_0().rounded_tr(u(ROUND)))
            .child(div().absolute().inset_0().rounded_tr(u(ROUND)).bg(fade))
    }

    fn pane(&self, card: &Card, table: Table, top: bool, look: &Look, cx: &mut Context<Self>) -> Div {
        let card = self.fresh(card, cx);
        let hover = Hover::of(&card, None, false, &clock());
        div()
            .relative()
            .flex()
            .when(!look.plain && table.beside, |pane| pane.child(Self::scene(&card, table, look)))
            .child(self.about(&card, &hover, table, top, look, cx).relative())
    }

    fn grip(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let deck = cx.weak_entity();
        self.toucher.area(move |touch, window, cx| {
            let one = f32::from(window.rem_size()) / 16.;
            deck.update(cx, |deck, cx| match touch {
                Touch::Down(at) => deck.hold(at, cx),
                Touch::Move(at) => deck.drag(at, one, cx),
                Touch::Up(_) => deck.let_go(false, cx),
                Touch::Lost => deck.let_go(true, cx),
            })
            .ok();
        })
    }

    fn swipes(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let deck = cx.weak_entity();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    let ScrollDelta::Pixels(by) = event.delta else { return };
                    if phase != DispatchPhase::Capture || event.source != ScrollSource::Touch {
                        return;
                    }
                    let over = hitbox.should_handle_scroll(window);
                    let one = f32::from(window.rem_size()) / 16.;
                    deck.update(cx, |deck, cx| deck.swiped(event, by, over, one, cx)).ok();
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    fn swiped(&mut self, event: &ScrollEvent, by: Point<Pixels>, over: bool, one: f32, cx: &mut Context<Self>) {
        let (start, phase) = (event.position, event.touch_phase);
        let ends = matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled);
        if phase == TouchPhase::Started {
            self.swipe = over.then_some(Swipe::Waits);
        }
        match self.swipe {
            Some(Swipe::Waits) if by.x != px(0.) && by.y == px(0.) && !ends => {
                self.hold(start, cx);
                self.drag(start + by, one, cx);
                self.swipe = self.pull.is_some().then_some(Swipe::Goes(start + by));
            }
            Some(Swipe::Waits) => {
                if ends || by != Point::default() {
                    self.swipe = None;
                }
                return;
            }
            Some(Swipe::Goes(last)) => {
                self.drag(last + by, one, cx);
                self.swipe = (!ends).then_some(Swipe::Goes(last + by));
                if ends {
                    self.let_go(phase == TouchPhase::Cancelled, cx);
                }
            }
            None => return,
        }
        cx.stop_propagation();
    }

    fn fanned(
        &self,
        name: &'static str,
        card: Option<usize>,
        table: Table,
        from_middle: f32,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = table.slot(from_middle);
        let (part, back) = turned(if from_middle > 0. { slot.flip } else { 1. });
        let words = ((slot.open - 0.25) / 0.75).clamp(0., 1.);
        let art_wide = table.poster() * slot.tall / table.tall;
        let corner = ROUND * (1. - slot.open);
        let aside = art_wide * (1. - part) / 2.;
        let own = card.and_then(|at| self.cards.get(at));
        let top = name == MIDDLE && self.turn.is_none();
        let rests = self.turn.is_none() && self.pull.is_none() && self.back.is_none();
        let title = match own {
            Some(card) if !back => SharedString::from(card.title.clone()),
            _ => "Next card".into(),
        };
        let art = match own.filter(|_| !back) {
            Some(card) => {
                let now = art_wide * part;
                picture(cover_of(card))
                    .colour(card.color.clone().map(SharedString::from))
                    .made_for(px(table.poster()), px(table.tall))
                    .turned(part)
                    .absolute()
                    .top_0()
                    .left(u((art_wide - now) / 2.))
                    .w(u(now))
                    .h(u(slot.tall))
                    .rounded_l(u(ROUND))
                    .rounded_r(u(corner))
                    .into_any_element()
            }
            None => Self::back_of_card(art_wide, slot.tall, part, (ROUND, corner), look).into_any_element(),
        };
        let art = div().absolute().top_0().left(u(-aside)).w(u(art_wide)).h(u(slot.tall)).overflow_hidden().child(art);
        let pane = own.filter(|_| words > 0.).map(|card| {
            self.pane(card, table, top, look, cx)
                .absolute()
                .top_0()
                .left(u(art_wide))
                .w(u(table.wide - table.poster()))
                .h(u(table.tall))
                .opacity(words)
        });
        let dim = if back { DIM_BACK } else { DIM } * (1. - slot.near) + DEEPER * (slot.deep - 1.).max(0.);
        div()
            .id(name)
            .role(Role::Group)
            .aria_label(title)
            .absolute()
            .left(u(slot.left + aside))
            .top(u(slot.top))
            .w(u(slot.wide - 2. * aside))
            .h(u(slot.tall))
            .opacity(slot.seen)
            .overflow_hidden()
            .rounded(u(ROUND))
            .bg(look.float)
            .shadow(look.lifted())
            .block_mouse_except_scroll()
            .when(name == MIDDLE, |it| {
                it.cursor_grab().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|deck, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        deck.hold(event.position, cx);
                    }),
                )
            })
            .when(name != MIDDLE && rests, |it| {
                let on = from_middle > 0.;
                it.cursor_pointer().on_click(
                    cx.listener(move |deck, _, _, cx| if on { deck.next(false, 0., cx) } else { deck.before(0., cx) }),
                )
            })
            .child(art.when(name == MIDDLE, |art| art.child(self.grip(cx))))
            .children(pane)
            .when(name == MIDDLE, |it| it.child(self.swipes(cx)))
            .when(dim > 0., |it| it.child(div().absolute().inset_0().rounded(u(ROUND)).bg(gpui::black().opacity(dim))))
            .when(look.plain, |it| {
                it.child(div().absolute().inset_0().rounded(u(ROUND)).border_1().border_color(look.line))
            })
            .test_support()
            .into_any_element()
    }

    fn ahead(&self, by: usize) -> Option<Option<usize>> {
        let count = self.cards.len();
        match self.at + by {
            next if next < count => Some(Some(next)),
            _ if self.more => Some(None),
            next if by < count => Some(Some(next - count)),
            _ => None,
        }
    }

    fn fan(&self, table: Table, look: &Look, cx: &mut Context<Self>) -> Div {
        let (off, last) = match self.turn {
            Some(turn) => {
                let begins = if turn.out { 1. } else { -1. };
                let off = (begins + table.lean(turn.from)) * (1. - settled(turn.since));
                (off, if turn.out { turn.card } else { self.at.checked_sub(1) })
            }
            None => (table.lean(self.held()), self.at.checked_sub(1)),
        };
        let gone = LEFT.into_iter().enumerate();
        let gone = gone.filter_map(|(deep, name)| Some((name, Some(last?.checked_sub(deep)?), off - 1. - deep as f32)));
        let comes = RIGHT.into_iter().enumerate();
        let comes = comes.filter_map(|(deep, name)| Some((name, self.ahead(deep + 1)?, off + 1. + deep as f32)));
        let mut all: Vec<_> = gone.chain(comes).chain([(MIDDLE, Some(self.at), off)]).collect();
        all.retain(|(_, _, spot)| spot.abs() < PILE as f32 + 1.);
        all.sort_by(|one, two| two.2.abs().total_cmp(&one.2.abs()));
        let cards = all.into_iter().map(|(name, card, spot)| self.fanned(name, card, table, spot, look, cx));
        div().absolute().inset_0().children(cards.collect::<Vec<_>>())
    }

    fn held(&self) -> f32 {
        match (&self.pull, self.back) {
            (Some(pull), _) => pull.across,
            (_, Some((from, since))) => from * (1. - settled(since)),
            _ => 0.,
        }
    }

    fn back_of_card(wide: f32, tall: f32, part: f32, round: (f32, f32), look: &Look) -> Div {
        let (near, far) = (look.accent.opacity(0.34), look.accent.opacity(0.06));
        let ground = linear_gradient(160., linear_color_stop(near, 0.), linear_color_stop(far, 1.));
        let now = wide * part;
        let line = look.accent.opacity(0.3);
        div()
            .absolute()
            .top_0()
            .left(u((wide - now) / 2.))
            .w(u(now))
            .h(u(tall))
            .overflow_hidden()
            .bg(ground)
            .rounded_l(u(round.0))
            .rounded_r(u(round.1))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .absolute()
                    .top(u(14.))
                    .bottom(u(14.))
                    .left(u(14. * part))
                    .right(u(14. * part))
                    .rounded(u(14.))
                    .border_1()
                    .border_color(line),
            )
            .when(part > 0.35, |card| {
                card.child(icon("moon").size(u(wide.min(tall) * 0.3 * part)).text_color(look.accent))
            })
    }

    fn face(
        &self,
        card: &Card,
        table: Table,
        seat: Seat,
        (top, held): (bool, bool),
        look: &Look,
        cx: &mut Context<Self>,
    ) -> Div {
        let (part, back) = turned(seat.flip);
        let words = ((seat.flip - 0.45) / 0.55).clamp(0., 1.);
        let (art_wide, art_tall) = art_room(table);
        let cover = cover_of(card);
        let colour = card.color.clone().map(SharedString::from);
        let poster = |wide: f32, tall: f32| {
            let now = wide * part;
            picture(cover.clone())
                .colour(colour.clone())
                .made_for(px(wide), px(tall))
                .turned(part)
                .absolute()
                .top_0()
                .left(u((wide - now) / 2.))
                .w(u(now))
                .h(u(tall))
        };
        let art = div().relative().flex_none().w(u(art_wide)).h(u(art_tall)).overflow_hidden();
        let art = match (table.beside, back) {
            (true, true) => art.child(Self::back_of_card(art_wide, art_tall, part, (ROUND, 0.), look)),
            (true, false) => art.child(poster(art_wide, art_tall).rounded_l(u(ROUND))),
            (false, back) => {
                let (wide, tall) = poster_room(table);
                let soft = picture(cover.clone()).soft().absolute().inset_0().rounded_t(u(ROUND)).opacity(0.5 * words);
                let own = div().relative().w(u(wide)).h(u(tall));
                let own = if back {
                    own.child(Self::back_of_card(wide, tall, part, (12., 12.), look))
                } else {
                    own.child(poster(wide, tall).rounded(u(12.)).shadow(look.floating()))
                };
                art.child(soft).child(div().absolute().inset_0().flex().items_center().justify_center().child(own))
            }
        };
        let art = art.when(held, |art| art.child(self.grip(cx)));
        let pane = self.pane(card, table, top, look, cx).flex_1().min_w_0().min_h_0();
        div()
            .relative()
            .w(u(table.wide))
            .h(u(table.tall))
            .flex()
            .when(!table.beside, |all| all.flex_col())
            .child(art)
            .child(pane.opacity(words).when(words <= 0., |all| all.invisible()))
    }

    fn about(&self, card: &Card, hover: &Hover, table: Table, top: bool, look: &Look, cx: &mut Context<Self>) -> Div {
        let large = table.beside && !table.low;
        let side = if large { 32. } else { 16. };
        let brief = table.low || !table.beside && table.tall < BRIEF;
        let small = |words: SharedString| div().small_words().child(words);
        let score = hover.score.clone().map(|score| {
            let star = icon("star-fill").size(u(16.)).text_color(look.wait_mark);
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(u(5.))
                .strong_words()
                .text_color(look.text)
                .child(star)
                .child(score)
        });
        let year = card.season_year.filter(|year| *year > 0).map(|year| year.to_string());
        let studio = hover.rows.iter().find(|(name, _)| *name == "Studio").map(|(_, studio)| studio.clone());
        let format = Some(hover.format.clone()).filter(|format| !format.is_empty());
        let facts = [format, year, hover.episodes.clone(), hover.length.clone(), studio];
        let facts: Vec<_> = facts.into_iter().flatten().collect();
        let why = match (self.source, card.list_status) {
            (Source::ForYou, _) => Some("Picked for you".into()),
            (_, Some(status)) => Some(SharedString::from(format!("On {}", status_label(Some(status))))),
            _ => None,
        };
        let genres = card.genres.iter().take(4).map(|genre| {
            div()
                .h(u(26.))
                .px(u(10.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(look.text.opacity(0.18))
                .tiny_words()
                .text_color(look.body)
                .child(SharedString::from(genre.clone()))
        });
        let genres: Vec<_> = genres.collect();
        let status = hover.status.filter(|words| *words != "Finished");
        let synopsis = told(&hover.synopsis);
        let synopsis = if synopsis.is_empty() { "No description yet.".into() } else { synopsis };
        let goes_on = match top {
            true => self.words.max_offset().y + self.words.offset().y > px(1.),
            false => !table.beside,
        };
        let ends =
            linear_gradient(180., linear_color_stop(look.float.opacity(0.), 0.), linear_color_stop(look.float, 1.));
        let ends = goes_on.then(|| div().absolute().bottom_0().left_0().right_0().h(u(40.)).bg(ends));
        let words = div()
            .id("words")
            .flex_initial()
            .min_h_0()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .when(top, |words| {
                let scroll = self.words.clone();
                words.track_scroll(&self.words).on_scroll(move |event, _, cx| {
                    let down = matches!(event.delta, ScrollDelta::Lines(by) if by.x == 0.);
                    if down && scroll.max_offset().y > px(1.) {
                        cx.stop_propagation();
                    }
                })
            })
            .flex()
            .flex_col()
            .child(
                div()
                    .body_words()
                    .when(large, |words| words.text_size(u(15.)).line_height(u(23.)))
                    .text_color(look.body)
                    .child(synopsis),
            );
        let words = div()
            .map(|all| if table.beside { all.flex_initial() } else { all.flex_1() })
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .child(words)
            .children(ends);
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .p(u(side))
            .flex()
            .flex_col()
            .when(table.beside, |all| all.justify_end())
            .when(large, |all| all.pt(u(table.tall * 0.12)))
            .gap(u(if large { 16. } else { 10. }))
            .when(status.is_some() || why.is_some(), |all| {
                all.child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_wrap()
                        .gap(u(6.))
                        .children(status.map(|words| badge(words, Tone::Plain, cx)))
                        .children(why.map(|words| badge(words, Tone::Air, cx))),
                )
            })
            .child(
                div()
                    .flex_none()
                    .child(
                        div()
                            .id("deck-title")
                            .role(Role::Heading)
                            .aria_level(2)
                            .title_words()
                            .when(table.fans, |title| title.text_size(u(36.)).line_height(u(42.)))
                            .text_color(look.text)
                            .line_clamp(2)
                            .text_ellipsis()
                            .child(card.title.clone()),
                    )
                    .when(!hover.other_title.is_empty() && !brief, |all| {
                        all.child(small(hover.other_title.clone().into()).mt(u(4.)).text_color(look.muted).truncate())
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(12.))
                    .children(score)
                    .child(small(facts.join(" · ").into()).min_w_0().text_color(look.body).truncate()),
            )
            .when(!genres.is_empty() && !brief, |all| {
                all.child(div().flex().flex_none().flex_wrap().gap(u(6.)).children(genres))
            })
            .child(words)
            .child(self.foot(card, hover, table, top, cx))
    }

    fn foot(&self, card: &Card, hover: &Hover, table: Table, top: bool, cx: &mut Context<Self>) -> Div {
        let place = std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::default()));
        let seen = place.clone();
        let listed = card.list_status;
        let play = hover.play.clone().map(|(_, words)| {
            button("deck-play", words)
                .main()
                .icon("play")
                .on_click(cx.listener(|deck, _, window, cx| deck.play(window, cx)))
        });
        let words = listed.map_or("Plan to watch", |status| status_label(Some(status)));
        let list = button("deck-list", words)
            .icon(if listed.is_some() { "check" } else { "plus" })
            .on_click(cx.listener(move |deck, _, window, cx| deck.list(Some(At::Above(place.get())), window, cx)));
        let trailer = (top && !self.videos(cx).is_empty()).then(|| {
            let film = match table.fans {
                true => button("deck-trailer", "Trailer").icon("film"),
                false => icon_button("deck-trailer", "film", "Trailer"),
            };
            film.on_click(cx.listener(|deck, _, window, cx| deck.trailer(window, cx)))
        });
        let about = match table.low {
            true => icon_button("deck-details", "info", "Details"),
            false => button("deck-details", "Details"),
        };
        let about = about.on_click(cx.listener(|deck, _, window, cx| deck.details(window, cx)));
        let fills = !table.beside;
        let seat = || div().when(fills, |seat| seat.flex_grow(1.));
        let even = |button: Button| if fills { button.wide() } else { button };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(u(8.))
            .children(play.map(|play| seat().child(even(play))))
            .child(
                seat()
                    .relative()
                    .child(canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {}).absolute().inset_0())
                    .child(even(list)),
            )
            .child(seat().child(even(about)))
            .children(trailer)
            .when(table.fans, |foot| {
                let no = cx.listener(|deck, _: &gpui::ClickEvent, window, cx| deck.not_for_me(window, cx));
                foot.child(div().ml_auto().child(icon_button("deck-no", "thumbs-down", "Not for me").on_click(no)))
            })
    }

    fn seated(
        &self,
        name: &'static str,
        card: Option<usize>,
        table: Table,
        seat: Seat,
        top: bool,
        look: &Look,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let held = card == Some(self.at);
        let card = card.and_then(|at| self.cards.get(at));
        let inset = INSET * seat.depth;
        let (left, down) = (table.left + seat.across + inset, table.top + seat.down + 2. * SHIFT * seat.depth);
        let title = card.map(|card| SharedString::from(card.title.clone())).unwrap_or_default();
        let (wide, tall) = (table.wide - 2. * inset, table.tall - SHIFT * seat.depth);
        let inside = match card {
            Some(card) => self.face(card, table, seat, (top, held), look, cx).into_any_element(),
            None => div().size_full().into_any_element(),
        };
        div()
            .id(name)
            .role(Role::Group)
            .aria_label(title)
            .absolute()
            .left(u(left))
            .top(u(down))
            .w(u(wide))
            .h(u(tall))
            .opacity(seat.seen)
            .overflow_hidden()
            .rounded(u(ROUND))
            .bg(look.float)
            .border_1()
            .border_color(look.line)
            .shadow(look.lifted())
            .when(held || name != "deck-flying", |it| it.block_mouse_except_scroll())
            .when(held, |it| {
                it.cursor_grab().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|deck, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        deck.hold(event.position, cx);
                    }),
                )
            })
            .child(div().absolute().top(px(-1.)).left(u(-inset)).child(inside))
            .when(held, |it| it.child(self.swipes(cx)))
            .test_support()
            .into_any_element()
    }

    fn move_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let still = cx.reduce_motion();
        if self.turn.is_some_and(|turn| still || settled(turn.since) >= 1.) {
            self.turn = None;
            self.drop_refused();
        }
        if self.back.is_some_and(|(_, since)| still || settled(since) >= 1.) {
            self.back = None;
        }
        if self.turn.is_some() || self.back.is_some() {
            window.request_animation_frame();
        }
    }

    fn pile(&self, table: Table, wide: f32, look: &Look, cx: &mut Context<Self>) -> Div {
        let flat = Seat { across: 0., down: 0., depth: 0., flip: 1., seen: 1. };
        let held = self.held();
        let (rises, flies, under, flying, open) = match self.turn {
            Some(turn) => {
                let part = settled(turn.since);
                let gone = if turn.out { part } else { 1. - part };
                let reach = turn.side * ((wide + table.wide) / 2. + 40.);
                let from = if turn.out { turn.from } else { 0. };
                let seat = Seat {
                    across: from + (reach - from) * gone,
                    down: DROP * gone * gone,
                    seen: 1. - 0.4 * gone,
                    ..flat
                };
                let own = if turn.out { 0. } else { turn.from * (1. - part) };
                let up = if turn.out { part } else { 1. - part };
                let seen = peek(turn.from);
                let flip = if turn.out { seen + (1. - seen) * up } else { 1. };
                let under = Seat { across: own, depth: 1. - up, flip, ..flat };
                let open = if turn.out { 0. } else { peek(own) };
                (up, turn.card.map(|card| (card, seat)), turn.under, under, open)
            }
            None => {
                let seat = Seat { across: held, down: held.abs() * 0.05, ..flat };
                (1., None, self.at, seat, peek(held))
            }
        };
        let after = self.cards.len().saturating_sub(under + 1) + if self.more { 2 } else { 0 };
        let behind: Vec<_> = [2., 1.]
            .into_iter()
            .filter(|level| after as f32 >= *level)
            .map(|level| {
                let depth = level + 1. - rises;
                let flip = if level > 1. { 0. } else { open };
                let seat = Seat { across: 0., down: 0., depth, flip, seen: (3. - depth).clamp(0., 1.) };
                let name = if level > 1. { "deck-third" } else { "deck-second" };
                let next = (level < 2. && (flies.is_none() || open > 0.)).then_some(under + 1);
                self.seated(name, next.filter(|at| *at < self.cards.len()), table, seat, false, look, cx)
            })
            .collect();
        let top = flies.is_none();
        let mut all = div().absolute().inset_0().children(behind);
        all = all.child(self.seated("deck-card", Some(under), table, flying, top, look, cx));
        all.children(flies.map(|(card, seat)| self.seated("deck-flying", Some(card), table, seat, false, look, cx)))
    }

    fn controls(&self, table: Table, cx: &mut Context<Self>) -> Div {
        let first = (self.at == 0).then(|| SharedString::from("This is the first card"));
        let waits = self.dealing.is_some() && self.after().is_none();
        let back = icon_button("deck-back", "arrow-left", "The card before").usual().off(first);
        let back = back.on_click(cx.listener(|deck, _, _, cx| deck.before(0., cx)));
        let no = cx.listener(|deck, _: &gpui::ClickEvent, window, cx| deck.not_for_me(window, cx));
        let only =
            (!waits && !self.more && self.after().is_none()).then(|| SharedString::from("This is the only card"));
        let next = icon_button("deck-next", "arrow-right", "Next card").usual().busy(waits).off(only);
        let next = next.on_click(cx.listener(|deck, _, _, cx| deck.next(false, 0., cx)));
        if table.low {
            let side = div().absolute().w(u(44.)).flex().flex_col().gap(u(8.)).occlude();
            let middle = table.top + table.tall / 2. - 22.;
            return div().child(side.top(u(middle)).left(u(table.left - 62.)).child(back)).child(
                div()
                    .absolute()
                    .top(u(middle))
                    .left(u(table.left + table.wide + 18.))
                    .flex()
                    .flex_col()
                    .gap(u(8.))
                    .occlude()
                    .child(next)
                    .child(icon_button("deck-no", "thumbs-down", "Not for me").usual().on_click(no)),
            );
        }
        if table.fans {
            let spot =
                |left: f32| div().absolute().top(u(table.top + table.tall / 2. - 22.)).left(u(left - 22.)).occlude();
            let (left, right) = (table.left, table.left + table.wide);
            let back = (self.at > 0).then(|| spot(left).child(back.pill()));
            return div().children(back).child(spot(right).child(next.pill()));
        }
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(u(table.top + table.tall + 2. * SHIFT + 14.))
            .flex()
            .flex_col()
            .items_center()
            .gap(u(6.))
            .child(
                div()
                    .occlude()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(back)
                    .child(button("deck-no", "Not for me").icon("thumbs-down").on_click(no))
                    .child(next),
            )
    }

    fn head(&self, table: Table, cx: &mut Context<Self>) -> Div {
        let deck = cx.weak_entity();
        let filtered = !self.query.chips().is_empty();
        let all = segments("deck-from", "Pick from", self.source).floats();
        let all = Source::ALL.into_iter().fold(all, |all, source| match table.beside {
            true => all.part_with(source, source.icon(filtered), source.name(filtered)),
            false if source == Source::Plan && table.wide < SHORT_NAMES => all.part(source, "Plan"),
            false => all.part(source, source.name(filtered)),
        });
        let all = all.on_change(move |source, _, cx| {
            deck.update(cx, |deck, cx| deck.choose(source, cx)).ok();
        });
        let close = icon_button("deck-close", "x", "Close").on_click(|_, window, cx| {
            layers::close(window, cx);
        });
        if table.low {
            return div().absolute().top(u(16.)).right(u(16.)).occlude().child(close);
        }
        let head = div().absolute().top(u(table.top - HEAD)).left_0().right_0().flex().justify_center();
        if table.beside {
            let side = || div().absolute().top_0().h(u(FLOATS)).flex().items_center();
            let title = (table.wide >= TITLED).then(|| {
                side()
                    .left(u(table.left + 4.))
                    .section_words()
                    .text_color(look::of(cx).text)
                    .child(div().id("deck-name").role(Role::Heading).aria_level(1).child("Surprise me"))
            });
            let close = side().right(u(table.left)).child(div().occlude().child(close.usual().pill()));
            return head.children(title).child(div().occlude().child(all)).child(close);
        }
        head.child(div().occlude().flex().items_center().gap(u(8.)).child(all).child(close))
    }

    fn nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let centre = || div().absolute().inset_0().flex().items_center().justify_center();
        if let Some(why) = self.fault.clone() {
            let again = cx.listener(|deck, _: &gpui::ClickEvent, _, cx| deck.refill(cx));
            let told = empty("cloud-off", "Couldn't draw a card").line(why);
            let told = told.button(button("deck-again", "Try again").main().on_click(again));
            return centre().child(div().occlude().child(told)).into_any_element();
        }
        if self.dealing.is_some() {
            let words = div().body_words().text_color(look.body).child("Shuffling…");
            let wait = div().flex().flex_col().items_center().gap(u(12.)).child(spinner("deck-wait", 28., look.body));
            return centre().child(wait.occlude().child(words)).into_any_element();
        }
        let (title, line) = self.source.nothing();
        centre().child(div().occlude().child(empty("shuffle", title).line(line))).into_any_element()
    }
}

impl Render for Deck {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let one = f32::from(window.rem_size()) / 16.;
        let size = window.viewport_size();
        let (wide, tall) = (f32::from(size.width) / one, f32::from(size.height) / one);
        let table = table(wide, tall);
        let empty = self.cards.is_empty();
        let (art_wide, art_tall) = poster_room(table);
        for card in self.cards.iter().skip(self.at + 1).take(COVERS) {
            picture(cover_of(card)).made_for(px(art_wide), px(art_tall)).ahead(window, cx);
            if !look.plain {
                let (wide, tall) = (px(table.wide - table.poster()), px(table.tall * SCENE));
                let light = wide_art(card).or_else(|| cover_of(card));
                picture(light).soft().made_for(wide, tall).ahead(window, cx);
                if let Some(art) = wide_art(card).filter(|_| table.beside) {
                    picture(art).made_for(wide, tall).ahead(window, cx);
                }
            }
        }
        self.move_on(window, cx);
        let cards = (!empty).then(|| match table.fans {
            true => self.fan(table, &look, cx),
            false => self.pile(table, wide, &look, cx),
        });
        let nothing = empty.then(|| self.nothing(cx));
        let controls = (!empty).then(|| self.controls(table, cx));
        let (beneath, above) = if table.low { (controls, None) } else { (None, controls) };
        let held = self.pull.is_some() && self.swipe.is_none() && !self.toucher.is_held();
        let deck = cx.entity();
        let hears = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let own = deck.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        own.update(cx, |deck, cx| match event.pressed_button {
                            Some(MouseButton::Left) => deck.drag(event.position, one, cx),
                            _ => deck.let_go(false, cx),
                        });
                    }
                });
                let own = deck.clone();
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        own.update(cx, |deck, cx| deck.let_go(false, cx));
                    }
                });
            },
        );
        div()
            .id("deck")
            .track_focus(&self.focus)
            .absolute()
            .inset_0()
            .overflow_hidden()
            .on_key_down(cx.listener(Self::key))
            .on_scroll(cx.listener(|deck, event: &ScrollEvent, _, cx| deck.wheeled(event, cx)))
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.defer(cx, |window, cx| {
                    layers::close(window, cx);
                });
            })
            .child(self.lights(&look))
            .children(beneath)
            .children(cards)
            .children(nothing)
            .children(above)
            .child(self.head(table, cx))
            .when(held, |all| all.child(hears.absolute().inset_0()))
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, point};

    use super::*;
    use crate::server::Place as Server;
    use crate::server::tests::{Fake, reply};

    fn finger(by: f32, phase: TouchPhase) -> ScrollEvent {
        ScrollEvent {
            position: point(px(300.), px(500.)),
            delta: ScrollDelta::Pixels(point(px(by), px(0.))),
            touch_phase: phase,
            source: ScrollSource::Touch,
            ..ScrollEvent::default()
        }
    }

    #[gpui_kit::test]
    fn a_finger_moves_the_card_until_it_lifts(cx: &mut TestAppContext) {
        let deck = cx.update(|cx| cx.new(|cx| Deck::bare(Query::default(), cx)));
        deck.update(cx, |deck, cx| {
            deck.more = false;
            deck.cards = (1..5).map(|id| Card { id, ..Card::default() }).collect();
            let mut send = |deck: &mut Deck, by: f32, phase| {
                deck.swiped(&finger(by, phase), point(px(by), px(0.)), true, 1., cx);
                deck.wheeled(&finger(by, phase), cx);
            };
            send(deck, -20., TouchPhase::Started);
            for _ in 0..6 {
                send(deck, -20., TouchPhase::Moved);
            }
            assert_eq!((deck.at, deck.pull.map(|pull| pull.across)), (0, Some(-140.)));
            send(deck, 0., TouchPhase::Ended);
            assert_eq!((deck.at, deck.pull.is_none()), (1, true));
            for _ in 0..4 {
                send(deck, -60., TouchPhase::Moved);
            }
            send(deck, -5., TouchPhase::Ended);
            assert_eq!((deck.at, deck.pull.is_none()), (1, true));
            send(deck, 20., TouchPhase::Started);
            send(deck, 130., TouchPhase::Moved);
            send(deck, 0., TouchPhase::Cancelled);
            assert_eq!((deck.at, deck.back.is_some()), (1, true));
        });
    }

    #[gpui_kit::test]
    fn a_refused_card_does_not_come_back(cx: &mut TestAppContext) {
        let deck = cx.update(|cx| cx.new(|cx| Deck::bare(Query::default(), cx)));
        deck.update(cx, |deck, cx| {
            deck.more = false;
            deck.cards = (1..4).map(|id| Card { id, ..Card::default() }).collect();
            let ids = |deck: &Deck| deck.cards.iter().map(|card| card.id).collect::<Vec<_>>();
            deck.next(false, 0., cx);
            deck.next(false, 0., cx);
            deck.refused = Some(2);
            deck.next(false, 0., cx);
            assert_eq!((ids(deck), deck.at), (vec![1, 3], 0));
            deck.refused = Some(1);
            deck.drop_refused();
            assert_eq!((ids(deck), deck.at, deck.after()), (vec![3], 0, None));
            deck.refused = Some(3);
            deck.drop_refused();
            assert!(deck.cards.is_empty() && deck.at == 0);
        });
    }

    #[test]
    fn a_lost_connection_keeps_the_rest_of_the_plan() {
        let fake = Fake::start(|_, asked, line| {
            if asked.contains("/api/anime/2/") {
                reply(line, 200, "", r#"{"id":2,"title":"Two"}"#);
            }
        });
        let yoru = Client::new(Server::at(&fake.base)).once();
        let dealt = from_plan(&yoru, (vec![1, 2, 3, 4], true), &HashSet::from([1]), 7).unwrap();
        assert_eq!(dealt.cards.iter().map(|card| card.id).collect::<Vec<_>>(), [2]);
        assert_eq!((dealt.rest, dealt.more), (vec![3, 4], true));
        assert!(from_plan(&yoru, (vec![3, 4], true), &HashSet::new(), 7).is_err());
    }
}
