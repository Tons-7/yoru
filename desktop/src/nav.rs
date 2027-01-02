#![allow(dead_code)]

use std::collections::{HashMap, HashSet};

use gpui::prelude::*;
use gpui::{App, ClickEvent, Context, Entity, Global, Window, WindowId};

use crate::parts::flight;
use crate::player::trailer::Clip;
use crate::state::fetching::ShowPage;
use crate::state::places::{Place, Watch};
use crate::state::store::{self, Look};
use crate::state::tabs::{Desk, Entry, How, MOST_TABS, Opened, Scroll, Shape, Tabs};
use crate::state::undo;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Top {
    pub stage: bool,
    pub scrolled: bool,
}

pub struct Yoru {
    pub desk: Desk,
    windows: HashMap<WindowId, u64>,
    away: HashSet<WindowId>,
    tops: HashMap<u64, Top>,
    naming: HashMap<u64, Entity<Naming>>,
    pub trailer: Option<(u64, Clip)>,
}

struct Held(Entity<Yoru>);

impl Global for Held {}

pub fn install(desk: Desk, cx: &mut App) {
    let yoru = cx.new(|_| Yoru {
        desk,
        windows: HashMap::new(),
        away: HashSet::new(),
        tops: HashMap::new(),
        naming: HashMap::new(),
        trailer: None,
    });
    cx.set_global(Held(yoru));
}

pub fn yoru(cx: &App) -> Entity<Yoru> {
    cx.global::<Held>().0.clone()
}

pub fn known(cx: &App) -> Option<Entity<Yoru>> {
    cx.try_global::<Held>().map(|held| held.0.clone())
}

pub fn in_front(act: impl FnOnce(&mut Window, &mut App) + 'static, cx: &mut App) {
    cx.defer(move |cx| {
        let window = cx.active_window().or_else(|| cx.windows().first().copied());
        if let Some(window) = window {
            window.update(cx, |_, window, cx| act(window, cx)).ok();
        }
    });
}

impl Yoru {
    pub fn add_window(&mut self, window: WindowId, id: u64) {
        self.windows.insert(window, id);
    }

    pub fn drop_window(&mut self, window: WindowId) {
        self.windows.remove(&window);
        self.away.remove(&window);
    }

    pub fn put_away(&mut self, window: WindowId, away: bool) -> bool {
        if away {
            self.away.insert(window);
        } else {
            self.away.remove(&window);
        }
        self.seen()
    }

    fn seen(&self) -> bool {
        self.windows.keys().any(|window| !self.away.contains(window))
    }

    pub fn holds(&self, window: &Window) -> bool {
        self.windows.contains_key(&window.window_handle().window_id())
    }

    pub fn window_of(&self, window: &Window) -> u64 {
        self.windows.get(&window.window_handle().window_id()).copied().unwrap_or_else(|| self.desk.main().id)
    }

    fn tabs_in(&self, window: &Window) -> &Tabs {
        self.tabs(self.window_of(window))
    }

    pub fn tabs(&self, window: u64) -> &Tabs {
        self.desk.window(window).unwrap_or_else(|| self.desk.main())
    }

    pub fn top(&self, entry: u64) -> Top {
        self.tops.get(&entry).copied().unwrap_or_default()
    }

    pub fn forget(&mut self, alive: &[u64]) {
        self.tops.retain(|entry, _| alive.contains(entry));
    }

    fn act<T>(&mut self, window: u64, act: impl FnOnce(&mut Desk, u64) -> T, cx: &mut Context<Self>) -> T {
        let done = act(&mut self.desk, window);
        cx.notify();
        done
    }
}

fn act<T>(window: &Window, cx: &mut App, act: impl FnOnce(&mut Desk, u64) -> T) -> T {
    yoru(cx).update(cx, |yoru, cx| {
        let id = yoru.window_of(window);
        yoru.act(id, act, cx)
    })
}

pub fn how(event: &ClickEvent, cx: &App) -> How {
    let modifiers = event.modifiers();
    match (event.is_middle_click() || modifiers.secondary(cx), modifiers.shift) {
        (true, true) => How::Front,
        (true, false) => How::Behind,
        _ => How::Here,
    }
}

fn too_many(cx: &mut App) {
    undo::warn(format!("{MOST_TABS} tabs are open. Close one first."), None, cx);
}

pub fn one_more(window: &Window, cx: &mut App, turn: impl FnOnce(&mut Tabs) -> Option<u64>) -> bool {
    let full = yoru(cx).read(cx).tabs_in(window).list().len() >= MOST_TABS;
    if full {
        too_many(cx);
        return false;
    }
    tabs(window, cx, turn).flatten().is_some()
}

pub fn open(place: Place, window: &mut Window, cx: &mut App) -> Opened {
    open_as(place, How::Here, window, cx)
}

pub fn open_as(place: Place, how: How, window: &mut Window, cx: &mut App) -> Opened {
    if let (Place::Show(show), How::Here) = (&place, how) {
        flight::off(*show, window, cx);
    }
    let opened = act(window, cx, |desk, id| desk.open(id, place, how));
    match opened {
        Opened::TooMany => too_many(cx),
        Opened::Tab(tab) => name_soon(tab, window, cx),
        _ => {}
    }
    opened
}

struct Naming {
    spot: Spot,
    page: store::Watch<ShowPage>,
}

impl Naming {
    fn settle(&mut self, cx: &mut Context<Self>) {
        let named = self.page.data(cx).map(|page| {
            let cover = Some(page.facts.cover.clone()).filter(|cover| !cover.is_empty());
            (page.title.clone(), cover.or_else(|| page.cover.clone()).unwrap_or_default())
        });
        if named.is_none() && !matches!(self.page.look(cx), Look::Failed(_)) {
            return;
        }
        let entry = self.spot.entry;
        if let Some((title, cover)) = named {
            self.spot.call(&title, &cover, cx);
        }
        cx.defer(move |cx| yoru(cx).update(cx, |yoru, _| drop(yoru.naming.remove(&entry))));
    }
}

fn name_soon(tab: u64, window: &Window, cx: &mut App) {
    let all = yoru(cx);
    let (own, entry, place) = {
        let all = all.read(cx);
        let own = all.window_of(window);
        let Some(tab) = all.tabs(own).list().iter().find(|it| it.id == tab) else { return };
        (own, tab.entry().id, tab.entry().place.clone())
    };
    let Place::Show(show) = place else { return };
    let naming = cx.new(|cx| {
        cx.observe_self(|naming: &mut Naming, cx| naming.settle(cx)).detach();
        Naming { spot: Spot { window: own, entry }, page: store::watch(ShowPage(show), cx) }
    });
    all.update(cx, |all, _| {
        let open: Vec<_> = all.tabs(own).list().iter().map(|tab| tab.entry().id).collect();
        all.naming.retain(|entry, _| open.contains(entry));
        all.naming.insert(entry, naming.clone());
    });
    naming.update(cx, |naming, cx| naming.settle(cx));
}

pub fn change(place: Place, window: &Window, cx: &mut App) {
    act(window, cx, |desk, id| desk.turn(id, |tabs| tabs.change(place)));
}

pub fn back(window: &Window, cx: &mut App) -> bool {
    act(window, cx, Desk::back)
}

pub fn forward(window: &Window, cx: &mut App) -> bool {
    act(window, cx, Desk::forward)
}

pub fn step(by: isize, window: &Window, cx: &mut App) {
    act(window, cx, |desk, id| desk.turn(id, |tabs| tabs.step(by)));
}

pub fn tabs<T>(window: &Window, cx: &mut App, turn: impl FnOnce(&mut Tabs) -> T) -> Option<T> {
    act(window, cx, |desk, id| desk.turn(id, turn))
}

pub fn play(watch: Watch, window: &Window, cx: &mut App) {
    act(window, cx, |desk, id| desk.play(id, watch));
}

pub fn trailer(clip: Option<Clip>, window: &Window, cx: &mut App) {
    yoru(cx).update(cx, |yoru, cx| {
        let id = yoru.window_of(window);
        yoru.trailer = clip.map(|clip| (id, clip));
        cx.notify();
    });
}

pub fn shape(shape: Shape, window: &Window, cx: &mut App) {
    act(window, cx, |desk, _| desk.shape(shape));
}

pub fn stop(window: &Window, cx: &mut App) {
    act(window, cx, |desk, _| desk.stop());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub window: u64,
    pub entry: u64,
}

impl Spot {
    fn edit(self, cx: &mut App, edit: impl FnOnce(&mut Entry) -> bool) {
        yoru(cx).update(cx, |yoru, cx| {
            let changed = yoru.desk.turn(self.window, |tabs| tabs.entry_mut(self.entry).is_some_and(edit));
            if changed == Some(true) {
                cx.notify();
            }
        });
    }

    pub fn read<T>(self, cx: &mut App, read: impl FnOnce(&Entry) -> T) -> Option<T> {
        yoru(cx).update(cx, |yoru, _| {
            yoru.desk.turn(self.window, |tabs| tabs.entry_mut(self.entry).map(|entry| read(entry))).flatten()
        })
    }

    pub fn call(self, name: &str, cover: &str, cx: &mut App) {
        self.edit(cx, |entry| {
            let new = entry.name != name || entry.cover != cover;
            if new {
                (entry.name, entry.cover) = (name.into(), cover.into());
            }
            new
        });
    }

    pub fn keep(self, key: &str, value: &str, cx: &mut App) {
        self.edit(cx, |entry| {
            entry.keep(key, value);
            false
        });
    }

    pub fn note(self, key: &str, cx: &mut App) -> String {
        self.read(cx, |entry| entry.note(key).to_string()).unwrap_or_default()
    }

    pub fn scrolled_to(self, scroll: Scroll, cx: &mut App) {
        self.edit(cx, |entry| {
            entry.scroll = scroll;
            false
        });
    }

    pub fn scroll(self, cx: &mut App) -> Scroll {
        self.read(cx, |entry| entry.scroll).unwrap_or_default()
    }

    pub fn top(self, top: Top, cx: &mut App) {
        yoru(cx).update(cx, |yoru, cx| {
            if yoru.top(self.entry) != top {
                yoru.tops.insert(self.entry, top);
                cx.notify();
            }
        });
    }
}
