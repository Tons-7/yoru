#![allow(dead_code, unused_imports)]

mod board;
pub mod colour;
mod decode;
mod fetch;
mod picture;
mod scale;
mod shelf;
#[cfg(test)]
mod tests;
mod want;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc;
use gpui::{App, AppContext, EntityId, Global, RenderImage, SharedString};

use board::{Answer, Board, News};
use colour::Colour;
use decode::size_of;
use shelf::Shelf;
use want::{Turn, Want};

pub use decode::{paintable, whole};
pub use fetch::Place;
pub use picture::{Picture, picture};
pub use want::real;

const ROOM: usize = 128 << 20;
const SHELF: u64 = 512 << 20;
const FADE: Duration = Duration::from_millis(150);
const QUICK_FADE: Duration = Duration::from_millis(80);
const ASK_AGAIN: Duration = Duration::from_secs(300);
const ASK_SOON: Duration = Duration::from_secs(15);
const MOST_AHEAD: usize = 96;
const MOST_KNOWN: usize = 2000;
const AT_ONCE: usize = 24;

pub struct Setup {
    pub place: Place,
    pub folder: Option<PathBuf>,
    pub room: usize,
    pub shelf: u64,
}

impl Default for Setup {
    fn default() -> Self {
        Self { place: Place::default(), folder: usual_folder(), room: ROOM, shelf: SHELF }
    }
}

fn usual_folder() -> Option<PathBuf> {
    if cfg!(target_os = "android") {
        return crate::state::folder("pictures");
    }
    let named = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let caches = if cfg!(windows) {
        named("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        named("HOME")?.join("Library").join("Caches")
    } else {
        named("XDG_CACHE_HOME").or_else(|| Some(named("HOME")?.join(".cache")))?
    };
    Some(caches.join("yoru-desktop").join("pictures"))
}

pub fn fetch_once(base: &str, url: &str) -> Option<Vec<u8>> {
    let web = fetch::Web::new(Place { base: base.into(), headers: Vec::new() });
    match web.get(&web.full(url), None, 0, &AtomicBool::new(false)) {
        Ok(fetch::Got::New { bytes, .. }) => Some(bytes),
        _ => None,
    }
}

enum State {
    Waiting { id: u64, turn: Turn, asked: Vec<EntityId> },
    Ready { image: Arc<RenderImage>, bytes: usize, fading: Option<Instant> },
}

struct Held {
    state: State,
    seat: Rc<()>,
    used: u64,
}

impl Held {
    fn free(&self) -> bool {
        Rc::strong_count(&self.seat) == 1
    }
}

#[derive(Default)]
struct Known {
    sizes: Vec<Want>,
    glimpse: Option<(Arc<RenderImage>, Colour)>,
    failed: Option<(Instant, Duration)>,
    used: u64,
}

struct Store {
    board: Arc<Board>,
    held: HashMap<Want, Held>,
    known: HashMap<SharedString, Known>,
    clock: u64,
    bytes: usize,
    room: usize,
}

impl Drop for Store {
    fn drop(&mut self) {
        self.board.close();
    }
}

#[derive(Default)]
struct Shown {
    image: Option<Arc<RenderImage>>,
    under: Option<Arc<RenderImage>>,
    fading: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub held: usize,
    pub bytes: usize,
    pub known: usize,
    pub waiting: usize,
    pub on_disk: u64,
}

#[derive(Clone)]
pub struct Pictures(Rc<RefCell<Store>>);

impl Global for Pictures {}

struct Ticket {
    want: Want,
    seat: Rc<()>,
    store: Rc<RefCell<Store>>,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.store.borrow_mut().leave(&self.want, &self.seat);
    }
}

fn eased(part: f32) -> f32 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

impl Store {
    fn leave(&mut self, want: &Want, seat: &Rc<()>) {
        self.clock += 1;
        let Some(held) = self.held.get_mut(want).filter(|held| Rc::ptr_eq(&held.seat, seat)) else { return };
        held.used = self.clock;
        if Rc::strong_count(seat) == 2
            && let State::Waiting { id, .. } = held.state
        {
            self.board.cancel(id);
            self.lose(want);
        }
    }

    fn lose(&mut self, want: &Want) -> Option<Held> {
        if let Some(known) = self.known.get_mut(&want.url) {
            known.sizes.retain(|size| size != want);
            if known.sizes.is_empty() && known.glimpse.is_none() && known.failed.is_none() {
                self.known.remove(&want.url);
            }
        }
        self.held.remove(want)
    }

    fn failed(&self, url: &SharedString) -> bool {
        self.known.get(url).and_then(|known| known.failed).is_some_and(|(at, wait)| at.elapsed() < wait)
    }

    fn stand_in(&self, want: &Want) -> Option<Arc<RenderImage>> {
        let known = self.known.get(&want.url)?;
        let sizes = known.sizes.iter().filter(|size| size.soft == want.soft && *size != want);
        let ready = sizes.filter_map(|size| match &self.held.get(size)?.state {
            State::Ready { image, .. } => Some(image),
            State::Waiting { .. } => None,
        });
        ready.max_by_key(|image| size_of(image)).or(known.glimpse.as_ref().map(|(image, _)| image)).cloned()
    }

    fn look(&mut self, want: &Want, turn: Turn, view: Option<EntityId>, fade: Duration) -> Shown {
        self.clock += 1;
        let clock = self.clock;
        if let Some(known) = self.known.get_mut(&want.url) {
            known.used = clock;
        }
        if let Some(held) = self.held.get_mut(want) {
            held.used = clock;
            match &mut held.state {
                State::Ready { image, fading, .. } => {
                    let part = fading.map_or(1., |since| since.elapsed().as_secs_f32() / fade.as_secs_f32());
                    let image = Some(image.clone());
                    if part >= 1. {
                        *fading = None;
                        return Shown { image, ..Default::default() };
                    }
                    return Shown { image, under: self.stand_in(want), fading: Some(eased(part)) };
                }
                State::Waiting { id, turn: before, asked } => {
                    if *before != turn && (view.is_some() || turn < *before) {
                        *before = turn;
                        self.board.turn(*id, turn);
                    }
                    if let Some(view) = view.filter(|view| !asked.contains(view)) {
                        asked.push(view);
                    }
                }
            }
        } else if !self.failed(&want.url) {
            let id = self.board.ask(want.clone(), turn);
            let state = State::Waiting { id, turn, asked: view.into_iter().collect() };
            self.held.insert(want.clone(), Held { state, seat: Rc::default(), used: clock });
            let known = self.known.entry(want.url.clone()).or_default();
            known.used = clock;
            known.sizes.push(want.clone());
        }
        Shown { under: self.stand_in(want), ..Default::default() }
    }

    fn arrived(&mut self, news: News, cx: &mut App) -> Vec<EntityId> {
        let News { id, want, answer } = news;
        let Some(held) = self.held.get_mut(&want) else { return Vec::new() };
        let current = match &held.state {
            State::Waiting { id: waiting, .. } => *waiting == id,
            State::Ready { .. } => true,
        };
        if !current {
            return Vec::new();
        }
        let known = self.known.entry(want.url.clone()).or_default();
        match answer {
            Answer::Ready(ready) => {
                let first = known.glimpse.is_none();
                known.failed = None;
                let glimpse = known.glimpse.replace((ready.glimpse, ready.colour));
                let since = first.then(Instant::now);
                let state = State::Ready { image: ready.image, bytes: ready.bytes, fading: since };
                let before = std::mem::replace(&mut held.state, state);
                self.bytes += ready.bytes;
                if let Some((image, _)) = glimpse {
                    cx.drop_image(image, None);
                }
                match before {
                    State::Waiting { asked, .. } => asked,
                    State::Ready { image, bytes, .. } => {
                        self.bytes -= bytes;
                        cx.drop_image(image, None);
                        cx.refresh_windows();
                        Vec::new()
                    }
                }
            }
            Answer::Missing { passing } => {
                if let State::Ready { .. } = held.state {
                    return Vec::new();
                }
                known.failed = Some((Instant::now(), if passing { ASK_SOON } else { ASK_AGAIN }));
                match self.lose(&want).map(|held| held.state) {
                    Some(State::Waiting { asked, .. }) => asked,
                    _ => Vec::new(),
                }
            }
        }
    }

    fn drop_ready(&mut self, want: &Want, cx: &mut App) {
        if let Some(Held { state: State::Ready { image, bytes, .. }, .. }) = self.lose(want) {
            self.bytes -= bytes;
            cx.drop_image(image, None);
        }
    }

    fn make_room(&mut self, cx: &mut App) {
        if self.bytes > self.room {
            let free = self.held.iter().filter(|(_, held)| held.free() && matches!(held.state, State::Ready { .. }));
            let mut free: Vec<_> = free.map(|(want, held)| (held.used, want.clone())).collect();
            free.sort_unstable_by_key(|(used, _)| *used);
            for (_, want) in free {
                if self.bytes <= self.room / 10 * 9 {
                    break;
                }
                self.drop_ready(&want, cx);
            }
        }
        if self.known.len() > MOST_KNOWN {
            let mut old: Vec<_> = self.known.iter().filter(|(_, known)| known.sizes.is_empty()).collect();
            old.sort_unstable_by_key(|(_, known)| known.used);
            let extra = self.known.len() - MOST_KNOWN / 10 * 9;
            let old: Vec<_> = old.into_iter().take(extra).map(|(url, _)| url.clone()).collect();
            for url in old {
                if let Some((image, _)) = self.known.remove(&url).and_then(|known| known.glimpse) {
                    cx.drop_image(image, None);
                }
            }
        }
    }

    fn look_ahead(&mut self, want: &Want) {
        let before = self.held.len();
        self.look(want, Turn::Ahead, None, FADE);
        if self.held.len() > before {
            self.thin_out();
        }
    }

    fn thin_out(&mut self) {
        let ahead = self.held.iter().filter_map(|(want, held)| match held.state {
            State::Waiting { id, .. } if held.free() => Some((held.used, id, want.clone())),
            _ => None,
        });
        let mut ahead: Vec<_> = ahead.collect();
        if ahead.len() <= MOST_AHEAD {
            return;
        }
        ahead.sort_unstable_by_key(|(used, _, _)| *used);
        ahead.truncate(ahead.len() - MOST_AHEAD);
        for (_, id, want) in ahead {
            self.board.cancel(id);
            self.lose(&want);
        }
    }
}

impl Pictures {
    pub fn install(setup: Setup, cx: &mut App) {
        let shelf = setup.folder.and_then(|folder| Shelf::open(&folder, setup.shelf).ok());
        let (tell, mut told) = mpsc::unbounded();
        let store = Rc::new(RefCell::new(Store {
            board: Board::start(shelf, setup.place, tell),
            held: HashMap::new(),
            known: HashMap::new(),
            clock: 0,
            bytes: 0,
            room: setup.room,
        }));
        let ours = Rc::downgrade(&store);
        cx.set_global(Self(store));
        cx.spawn(async move |cx| {
            while let Some(first) = told.next().await {
                let mut news = vec![first];
                while news.len() < AT_ONCE
                    && let Ok(more) = told.try_recv()
                {
                    news.push(more);
                }
                let Some(store) = ours.upgrade() else { return };
                cx.update(|cx| Self(store).arrived(news, cx));
            }
        })
        .detach();
    }

    fn of(cx: &mut App) -> Self {
        if !cx.has_global::<Self>() {
            Self::install(Setup::default(), cx);
        }
        cx.global::<Self>().clone()
    }

    fn arrived(&self, news: Vec<News>, cx: &mut App) {
        let mut store = self.0.borrow_mut();
        let (mut views, mut soon) = (Vec::new(), Vec::new());
        for news in news {
            let passing = matches!(news.answer, Answer::Missing { passing: true });
            let asked = store.arrived(news, cx);
            if passing {
                soon.extend_from_slice(&asked);
            }
            views.extend(asked);
        }
        store.make_room(cx);
        drop(store);
        if !soon.is_empty() {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(ASK_SOON + FADE).await;
                cx.update(|cx| soon.into_iter().for_each(|view| cx.notify(view)));
            })
            .detach();
        }
        views.sort_unstable();
        views.dedup();
        for view in views {
            cx.notify(view);
        }
    }

    fn fade(cx: &App) -> Duration {
        if cx.reduce_motion() { QUICK_FADE } else { FADE }
    }

    fn look(&self, want: &Want, turn: Turn, view: EntityId, cx: &App) -> Shown {
        self.0.borrow_mut().look(want, turn, Some(view), Self::fade(cx))
    }

    fn seat(&self, want: &Want, before: Option<Ticket>) -> Option<Ticket> {
        let seat = self.0.borrow().held.get(want)?.seat.clone();
        let kept = before.filter(|before| Rc::ptr_eq(&before.seat, &seat));
        Some(kept.unwrap_or_else(|| Ticket { want: want.clone(), seat, store: self.0.clone() }))
    }

    fn ahead(want: &Want, cx: &mut App) {
        Self::of(cx).0.borrow_mut().look_ahead(want);
    }

    pub fn best(url: &SharedString, cx: &mut App) -> Option<Arc<RenderImage>> {
        let pictures = Self::of(cx);
        let store = pictures.0.borrow();
        store.stand_in(&Want { width: 0, height: 0, ..Want::natural(url.clone()) })
    }

    pub fn colour(url: &SharedString, cx: &mut App) -> Option<Colour> {
        let pictures = Self::of(cx);
        let store = pictures.0.borrow();
        store.known.get(url)?.glimpse.as_ref().map(|(_, colour)| *colour)
    }

    pub fn failed(url: &SharedString, cx: &mut App) -> bool {
        Self::of(cx).0.borrow().failed(url)
    }

    pub fn try_again(cx: &mut App) {
        for known in Self::of(cx).0.borrow_mut().known.values_mut() {
            known.failed = None;
        }
        cx.refresh_windows();
    }

    pub fn move_to(place: Place, cx: &mut App) {
        let pictures = Self::of(cx);
        let mut store = pictures.0.borrow_mut();
        store.board.move_to(place);
        let old: Vec<Want> = store.held.keys().filter(|want| want.url.starts_with('/')).cloned().collect();
        for want in old {
            if let Some(State::Waiting { id, .. }) = store.held.get(&want).map(|held| &held.state) {
                store.board.cancel(*id);
            }
            store.drop_ready(&want, cx);
        }
        store.known.retain(|url, _| !url.starts_with('/'));
        drop(store);
        cx.refresh_windows();
    }

    pub fn clear_disk(cx: &mut App) {
        let board = Self::of(cx).0.borrow().board.clone();
        cx.background_spawn(async move {
            if let Some(shelf) = board.shelf() {
                shelf.clear();
            }
        })
        .detach();
    }

    pub fn report(cx: &mut App) -> Report {
        let pictures = Self::of(cx);
        let store = pictures.0.borrow();
        Report {
            held: store.held.values().filter(|held| matches!(held.state, State::Ready { .. })).count(),
            bytes: store.bytes,
            known: store.known.len(),
            waiting: store.board.waiting(),
            on_disk: store.board.shelf().map_or(0, Shelf::held),
        }
    }
}
