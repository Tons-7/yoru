use std::collections::BTreeMap;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

use super::places::{Place, Section, Watch, typed};

pub const MOST_TABS: usize = 40;
pub const MOST_WINDOWS: usize = 6;
pub const MENU_STEPS: usize = 10;
const MOST_ENTRIES: usize = 50;
const MOST_SHUT: usize = 20;
const SAVED_BEFORE: usize = 7;
const SAVED: usize = 10;
const MOST_NOTES: usize = 8;
const LONGEST_NOTE: usize = 200;
const LONGEST_COVER: usize = 1024;
const ALIVE_IN_TAB: usize = 8;
const ALIVE: usize = 24;
const VERSION: u64 = 1;
const LARGEST_FILE: u64 = 8 << 20;

static LAST: AtomicU64 = AtomicU64::new(0);

fn fresh() -> u64 {
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scroll {
    pub row: usize,
    pub offset: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub place: Place,
    pub name: String,
    pub cover: String,
    pub scroll: Scroll,
    notes: BTreeMap<String, String>,
    seen: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub id: u64,
    pinned: bool,
    entries: Vec<Entry>,
    at: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct Shut {
    tab: Tab,
    at: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tabs {
    pub id: u64,
    list: Vec<Tab>,
    open: usize,
    shut: Vec<Shut>,
    child: Option<u64>,
    opener: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Here,
    Behind,
    Front,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Full,
    Small,
    Own,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Video {
    pub watch: Watch,
    pub shape: Shape,
    pub window: u64,
    pub goes_on: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    Page,
    AlreadyHere,
    Tab(u64),
    Player,
    TooMany,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Pinned,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Fine,
    Newer,
    Broken,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Desk {
    windows: Vec<Tabs>,
    video: Option<Video>,
}

impl Entry {
    fn new(place: Place) -> Self {
        Self {
            id: fresh(),
            place,
            name: String::new(),
            cover: String::new(),
            scroll: Scroll::default(),
            notes: BTreeMap::new(),
            seen: 0,
        }
    }

    pub fn title(&self) -> String {
        if self.name.is_empty() { self.place.title() } else { self.name.clone() }
    }

    pub fn note(&self, key: &str) -> &str {
        self.notes.get(key).map_or("", String::as_str)
    }

    pub fn keep(&mut self, key: &str, value: &str) -> bool {
        if value.is_empty() {
            return self.notes.remove(key).is_some();
        }
        let room = self.notes.len() < MOST_NOTES || self.notes.contains_key(key);
        if !room || value.len() > LONGEST_NOTE || key.len() > LONGEST_NOTE {
            return false;
        }
        self.notes.insert(key.into(), value.into()).as_deref() != Some(value)
    }

    fn copy(&self) -> Self {
        Self { id: fresh(), ..self.clone() }
    }

    fn save(&self) -> Value {
        json!({
            "place": self.place.address(),
            "name": self.name,
            "cover": self.cover,
            "row": self.scroll.row,
            "offset": self.scroll.offset,
            "notes": self.notes,
        })
    }

    fn read(saved: &Value) -> Option<Self> {
        let text = |key: &str| saved[key].as_str().unwrap_or_default();
        let mut entry = Self::new(Place::read(text("place")).filter(|place| !matches!(place, Place::Watch(_)))?);
        entry.name = typed(text("name"));
        entry.cover = Some(text("cover")).filter(|cover| cover.len() <= LONGEST_COVER).unwrap_or_default().into();
        let offset = saved["offset"].as_f64().unwrap_or_default() as f32;
        entry.scroll = Scroll {
            row: saved["row"].as_u64().and_then(|row| usize::try_from(row).ok()).unwrap_or_default(),
            offset: if offset.is_finite() { offset } else { 0. },
        };
        for (key, value) in saved["notes"].as_object().into_iter().flatten().take(MOST_NOTES) {
            entry.keep(key, value.as_str().unwrap_or_default());
        }
        Some(entry)
    }
}

impl Tab {
    fn new(place: Place) -> Self {
        Self { id: fresh(), pinned: false, entries: vec![Entry::new(place)], at: 0 }
    }

    pub fn entry(&self) -> &Entry {
        &self.entries[self.at]
    }

    pub fn pinned(&self) -> bool {
        self.pinned
    }

    pub fn behind(&self) -> impl Iterator<Item = (isize, &Entry)> {
        self.entries[..self.at].iter().rev().enumerate().map(|(back, entry)| (-(back as isize) - 1, entry))
    }

    pub fn section(&self) -> Option<Section> {
        self.entries[..=self.at].iter().rev().find_map(|entry| entry.place.section())
    }

    pub fn ahead(&self) -> impl Iterator<Item = (isize, &Entry)> {
        self.entries[self.at + 1..].iter().enumerate().map(|(on, entry)| (on as isize + 1, entry))
    }

    fn mark(&mut self) {
        self.entries[self.at].seen = fresh();
    }

    fn go(&mut self, place: Place) -> bool {
        if self.entry().place == place {
            return false;
        }
        self.entries.truncate(self.at + 1);
        self.entries.push(Entry::new(place));
        let extra = self.entries.len().saturating_sub(MOST_ENTRIES);
        self.entries.drain(..extra);
        self.at = self.entries.len() - 1;
        self.mark();
        true
    }

    fn change(&mut self, place: Place) -> bool {
        if !place.takes_place_of(&self.entry().place) {
            return self.go(place);
        }
        if place.same_page(&self.entry().place) {
            self.entries[self.at].place = place;
        } else {
            self.entries[self.at] = Entry::new(place);
            self.mark();
        }
        true
    }

    fn step(&mut self, by: isize) -> bool {
        let to = self.at.checked_add_signed(by).filter(|to| *to < self.entries.len() && *to != self.at);
        if let Some(to) = to {
            self.at = to;
            self.mark();
        }
        to.is_some()
    }

    fn copy(&self) -> Self {
        let entries = self.entries.iter().map(Entry::copy).collect();
        Self { id: fresh(), pinned: false, entries, at: self.at }
    }

    fn untouched_home(&self) -> bool {
        self.entries.len() == 1 && self.entry().place == Place::Home
    }

    fn save(&self) -> Value {
        let first = self.at.saturating_sub(SAVED_BEFORE);
        let entries: Vec<Value> = self.entries.iter().skip(first).take(SAVED).map(Entry::save).collect();
        json!({ "pinned": self.pinned, "at": self.at - first, "entries": entries })
    }

    fn read(saved: &Value) -> Option<Self> {
        let wanted = saved["at"].as_u64().and_then(|at| usize::try_from(at).ok()).unwrap_or(usize::MAX);
        let (mut entries, mut at) = (Vec::new(), 0);
        for (place, entry) in saved["entries"].as_array()?.iter().take(MOST_ENTRIES).enumerate() {
            let Some(entry) = Entry::read(entry) else { continue };
            if place <= wanted {
                at = entries.len();
            }
            entries.push(entry);
        }
        let pinned = saved["pinned"].as_bool().unwrap_or(false);
        (!entries.is_empty()).then(|| Self { id: fresh(), pinned, entries, at })
    }
}

impl Tabs {
    fn new(mut tab: Tab) -> Self {
        tab.mark();
        Self { id: fresh(), list: vec![tab], open: 0, shut: Vec::new(), child: None, opener: None }
    }

    pub fn list(&self) -> &[Tab] {
        &self.list
    }

    pub fn open(&self) -> &Tab {
        &self.list[self.open]
    }

    pub fn entry(&self) -> &Entry {
        self.open().entry()
    }

    pub fn entry_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.list.iter_mut().flat_map(|tab| &mut tab.entries).find(|entry| entry.id == id)
    }

    pub fn go(&mut self, place: Place) -> bool {
        self.list[self.open].go(place)
    }

    pub fn change(&mut self, place: Place) -> bool {
        self.list[self.open].change(place)
    }

    pub fn step(&mut self, by: isize) -> bool {
        self.list[self.open].step(by)
    }

    pub fn add(&mut self, place: Place, front: bool) -> Option<u64> {
        let from = self.open().id;
        let after = self.child.and_then(|child| self.find(child)).unwrap_or(self.open);
        let id = self.insert(Tab::new(place), after + 1)?;
        self.child = Some(id);
        if front {
            self.choose(id);
            self.opener = Some(from);
        }
        Some(id)
    }

    pub fn blank(&mut self) -> Option<u64> {
        let from = self.open().id;
        let id = self.insert(Tab::new(Place::Home), self.list.len())?;
        self.choose(id);
        self.opener = Some(from);
        Some(id)
    }

    pub fn duplicate(&mut self, id: u64) -> Option<u64> {
        let at = self.find(id)?;
        let copy = self.insert(self.list[at].copy(), at + 1)?;
        self.choose(copy);
        self.opener = Some(id);
        Some(copy)
    }

    pub fn choose(&mut self, id: u64) -> bool {
        let Some(at) = self.find(id) else { return false };
        (self.child, self.opener) = (None, None);
        let moved = self.open != at;
        self.open = at;
        self.list[at].mark();
        moved
    }

    pub fn choose_next(&mut self) -> bool {
        self.choose(self.list[(self.open + 1) % self.list.len()].id)
    }

    pub fn choose_previous(&mut self) -> bool {
        self.choose(self.list[(self.open + self.list.len() - 1) % self.list.len()].id)
    }

    pub fn jump(&mut self, number: usize) -> bool {
        let at = if number == 9 { self.list.len() - 1 } else { number.wrapping_sub(1) };
        self.list.get(at).map(|tab| tab.id).is_some_and(|id| self.choose(id))
    }

    pub fn close(&mut self, id: u64) -> bool {
        let at = self.find(id);
        let Some(tab) = self.take(id) else { return false };
        self.shut.push(Shut { tab, at: at.unwrap_or_default() });
        self.trim();
        true
    }

    pub fn close_open(&mut self) -> bool {
        if !self.open().pinned {
            return self.close(self.open().id);
        }
        let free = self.list.iter().find(|tab| !tab.pinned).map(|tab| tab.id);
        free.is_some_and(|id| self.choose(id))
    }

    pub fn close_others(&mut self, id: u64) -> usize {
        let others: Vec<u64> = self.list.iter().filter(|tab| tab.id != id && !tab.pinned).map(|tab| tab.id).collect();
        if self.find(id).is_none() {
            return 0;
        }
        self.choose(id);
        others.into_iter().rev().filter(|other| self.close(*other)).count()
    }

    pub fn has_shut(&self) -> bool {
        !self.shut.is_empty()
    }

    pub fn can_reopen(&self) -> bool {
        self.has_shut() && self.list.len() < MOST_TABS
    }

    pub fn reopen(&mut self) -> Option<u64> {
        if !self.can_reopen() {
            return None;
        }
        let Shut { tab, at } = self.shut.pop()?;
        let id = self.insert(tab, at)?;
        self.choose(id);
        Some(id)
    }

    pub fn pin(&mut self, id: u64, on: bool) -> bool {
        let Some(at) = self.find(id).filter(|at| self.list[*at].pinned != on) else { return false };
        let open = self.open().id;
        let mut tab = self.list.remove(at);
        tab.pinned = on;
        self.list.insert(self.pins(), tab);
        self.open = self.find(open).unwrap_or(0);
        true
    }

    pub fn move_to(&mut self, id: u64, at: usize) -> bool {
        let Some(from) = self.find(id) else { return false };
        let (pins, open) = (self.pins(), self.open().id);
        let to = if self.list[from].pinned { at.min(pins - 1) } else { at.clamp(pins, self.list.len() - 1) };
        let tab = self.list.remove(from);
        self.list.insert(to, tab);
        self.open = self.find(open).unwrap_or(0);
        from != to
    }

    pub fn shift(&mut self, id: u64, by: isize) -> bool {
        self.find(id).is_some_and(|at| self.move_to(id, at.saturating_add_signed(by)))
    }

    pub fn alive(&self) -> Vec<u64> {
        let mut near: Vec<(u64, u64)> = Vec::new();
        for tab in &self.list {
            let mut own: Vec<_> = tab.entries.iter().map(|entry| (entry.seen, entry.id)).collect();
            own.sort_unstable_by(|a, b| b.cmp(a));
            near.extend(own.into_iter().take(ALIVE_IN_TAB));
        }
        near.sort_unstable_by(|a, b| b.cmp(a));
        let open = self.entry().id;
        let others = near.into_iter().map(|(_, id)| id).filter(|id| *id != open);
        std::iter::once(open).chain(others).take(ALIVE).collect()
    }

    fn find(&self, id: u64) -> Option<usize> {
        self.list.iter().position(|tab| tab.id == id)
    }

    fn pins(&self) -> usize {
        self.list.iter().take_while(|tab| tab.pinned).count()
    }

    fn insert(&mut self, tab: Tab, at: usize) -> Option<u64> {
        if self.list.len() >= MOST_TABS {
            return None;
        }
        let (id, open) = (tab.id, self.open().id);
        let pins = self.pins();
        let at = if tab.pinned { at.min(pins) } else { at.clamp(pins, self.list.len()) };
        self.list.insert(at, tab);
        self.open = self.find(open).unwrap_or(0);
        Some(id)
    }

    fn take(&mut self, id: u64) -> Option<Tab> {
        let at = self.find(id).filter(|_| self.list.len() > 1)?;
        let back = self.opener.and_then(|opener| self.list.iter().find(|tab| tab.id == opener)).map(|tab| tab.id);
        let was_open = self.open == at;
        let tab = self.list.remove(at);
        if self.open > at {
            self.open -= 1;
        }
        if was_open {
            self.open = back.and_then(|back| self.find(back)).unwrap_or(at.min(self.list.len() - 1));
            (self.child, self.opener) = (None, None);
            self.list[self.open].mark();
        }
        Some(tab)
    }

    fn trim(&mut self) {
        let extra = self.shut.len().saturating_sub(MOST_SHUT);
        self.shut.drain(..extra);
    }

    fn save(&self) -> Value {
        json!({ "open": self.open, "tabs": self.list.iter().map(Tab::save).collect::<Vec<_>>() })
    }

    fn read(saved: &Value) -> Option<Self> {
        let wanted = saved["open"].as_u64();
        let mut open = 0;
        let mut list = Vec::new();
        for (at, tab) in (0..).zip(saved["tabs"].as_array()?.iter().take(MOST_TABS)) {
            let Some(tab) = Tab::read(tab) else { continue };
            if Some(at) == wanted {
                open = tab.id;
            }
            list.push(tab);
        }
        list.sort_by_key(|tab| !tab.pinned);
        let first = list.first()?.id;
        let mut tabs = Self { id: fresh(), list, open: 0, shut: Vec::new(), child: None, opener: None };
        tabs.choose(if open == 0 { first } else { open });
        Some(tabs)
    }
}

impl Default for Desk {
    fn default() -> Self {
        Self { windows: vec![Tabs::new(Tab::new(Place::Home))], video: None }
    }
}

impl Desk {
    pub fn windows(&self) -> &[Tabs] {
        &self.windows
    }

    pub fn main(&self) -> &Tabs {
        &self.windows[0]
    }

    pub fn window(&self, id: u64) -> Option<&Tabs> {
        self.windows.iter().find(|tabs| tabs.id == id)
    }

    pub fn video(&self) -> Option<&Video> {
        self.video.as_ref()
    }

    pub fn covered(&self, window: u64) -> bool {
        self.video.as_ref().is_some_and(|video| video.window == window && video.shape == Shape::Full)
    }

    pub fn turn<T>(&mut self, window: u64, act: impl FnOnce(&mut Tabs) -> T) -> Option<T> {
        let tabs = self.windows.iter_mut().find(|tabs| tabs.id == window)?;
        let before = tabs.entry().id;
        let done = act(tabs);
        if tabs.entry().id != before {
            self.leave(window);
        }
        Some(done)
    }

    pub fn open(&mut self, window: u64, place: Place, how: How) -> Opened {
        let place = match (place, how) {
            (Place::Watch(watch), How::Here) => {
                self.play(window, watch);
                return Opened::Player;
            }
            (Place::Watch(watch), _) => Place::Show(watch.show),
            (place, _) => place,
        };
        if how != How::Here {
            let added = self.turn(window, |tabs| tabs.add(place, how == How::Front)).flatten();
            return added.map_or(Opened::TooMany, Opened::Tab);
        }
        let left = self.leave(window);
        let moved = self.turn(window, |tabs| tabs.go(place)).unwrap_or(false);
        if left || moved { Opened::Page } else { Opened::AlreadyHere }
    }

    pub fn back(&mut self, window: u64) -> bool {
        self.leave(window) || self.turn(window, |tabs| tabs.step(-1)).unwrap_or(false)
    }

    pub fn forward(&mut self, window: u64) -> bool {
        !self.covered(window) && self.turn(window, |tabs| tabs.step(1)).unwrap_or(false)
    }

    pub fn play(&mut self, window: u64, watch: Watch) {
        let own = self.video.as_ref().is_some_and(|video| video.shape == Shape::Own);
        let shape = if own { Shape::Own } else { Shape::Full };
        if self.window(window).is_some() {
            self.video = Some(Video { watch, shape, window, goes_on: true });
        }
    }

    pub fn play_next(&mut self, watch: Watch) -> bool {
        self.video.as_mut().map(|video| video.watch = watch).is_some()
    }

    pub fn forget_room(&mut self) {
        if let Some(video) = &mut self.video {
            video.watch.room = None;
        }
    }

    pub fn shape(&mut self, shape: Shape) -> bool {
        let changed = self.video.as_mut().filter(|video| video.shape != shape);
        changed.map(|video| video.shape = shape).is_some()
    }

    pub fn enlarge(&mut self, window: u64) -> bool {
        let known = self.window(window).is_some();
        let video = self.video.as_mut().filter(|_| known);
        video.map(|video| (video.window, video.shape) = (window, Shape::Full)).is_some()
    }

    pub fn goes_on(&mut self, on: bool) {
        if let Some(video) = &mut self.video {
            video.goes_on = on;
        }
    }

    pub fn leave(&mut self, window: u64) -> bool {
        let covered = self.covered(window);
        if covered {
            self.video = self.video.take().filter(|video| video.goes_on);
            self.shape(Shape::Small);
        }
        covered
    }

    pub fn stop(&mut self) -> Option<Video> {
        self.video.take()
    }

    pub fn split(&mut self, window: u64, tab: u64) -> Option<u64> {
        if self.windows.len() >= MOST_WINDOWS {
            return None;
        }
        let tab = self.turn(window, |tabs| tabs.take(tab)).flatten()?;
        let tabs = Tabs::new(tab);
        let id = tabs.id;
        self.windows.push(tabs);
        Some(id)
    }

    pub fn close_window(&mut self, id: u64) -> bool {
        let Some(at) = self.windows.iter().position(|tabs| tabs.id == id).filter(|_| self.windows.len() > 1) else {
            return false;
        };
        self.leave(id);
        let gone = self.windows.remove(at);
        let main = &mut self.windows[0];
        for tab in gone.shut.into_iter().map(|shut| shut.tab).chain(gone.list) {
            let pinned = tab.pinned && main.list.len() < MOST_TABS;
            if pinned {
                main.insert(tab, MOST_TABS);
            } else if !tab.untouched_home() {
                main.shut.push(Shut { tab: Tab { pinned: false, ..tab }, at: MOST_TABS });
            }
        }
        main.trim();
        let main = main.id;
        if let Some(video) = self.video.as_mut().filter(|video| video.window == id) {
            video.window = main;
        }
        true
    }

    pub fn save(&self) -> String {
        let windows: Vec<Value> = self.windows.iter().map(Tabs::save).collect();
        json!({ "version": VERSION, "windows": windows }).to_string()
    }

    pub fn read(text: &str, keep: Keep) -> (Self, Health) {
        let Ok(saved) = serde_json::from_str::<Value>(text) else { return (Self::default(), Health::Broken) };
        let Some(windows) = saved["windows"].as_array() else { return (Self::default(), Health::Broken) };
        let windows: Vec<Tabs> = windows.iter().take(MOST_WINDOWS).filter_map(Tabs::read).collect();
        let health = match saved["version"].as_u64() {
            Some(VERSION) if !windows.is_empty() => Health::Fine,
            Some(version) if version > VERSION => Health::Newer,
            _ => Health::Broken,
        };
        let desk = match keep {
            _ if windows.is_empty() => Self::default(),
            Keep::All => Self { windows, video: None },
            Keep::Pinned => Self::with_pins(windows),
        };
        (desk, health)
    }

    fn with_pins(windows: Vec<Tabs>) -> Self {
        let mut desk = Self::default();
        let main = &mut desk.windows[0];
        for tab in windows.into_iter().flat_map(|tabs| tabs.list) {
            if tab.pinned && main.list.len() < MOST_TABS {
                main.insert(tab, MOST_TABS);
            } else if !tab.untouched_home() {
                main.shut.push(Shut { tab: Tab { pinned: false, ..tab }, at: MOST_TABS });
            }
        }
        main.trim();
        let home = main.list.iter().find(|tab| tab.pinned && tab.entry().place == Place::Home).map(|tab| tab.id);
        if let Some(home) = home {
            main.take(main.open().id);
            main.choose(home);
        }
        desk
    }

    pub fn load(file: &Path, keep: Keep) -> (Self, Health) {
        let mut bytes = Vec::new();
        let read = File::open(file).and_then(|open| open.take(LARGEST_FILE).read_to_end(&mut bytes));
        if read.is_err_and(|why| why.kind() == ErrorKind::NotFound) {
            return (Self::default(), Health::Fine);
        }
        let (desk, health) = Self::read(&String::from_utf8_lossy(&bytes), keep);
        if health != Health::Fine {
            let _ = std::fs::copy(file, beside(file, "old"));
        }
        (desk, health)
    }

    pub fn store(&self, file: &Path) -> std::io::Result<()> {
        keep(file, &self.save())
    }
}

pub fn keep(file: &Path, text: &str) -> std::io::Result<()> {
    let ready = beside(file, "new");
    let mut open = File::create(&ready)?;
    open.write_all(text.as_bytes())?;
    open.sync_all()?;
    drop(open);
    std::fs::rename(&ready, file)
}

fn beside(file: &Path, end: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(".");
    name.push(end);
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::places::Library;

    fn show(id: i64) -> Place {
        Place::Show(id)
    }

    #[test]
    fn a_show_belongs_to_the_page_it_was_opened_from() {
        let mut tabs = Tabs::new(Tab::new(Place::Home));
        tabs.go(show(1));
        assert_eq!(tabs.open().section(), Some(Section::Home));
        tabs.go(Place::Library(Library::default()));
        tabs.go(show(2));
        assert_eq!(tabs.open().section(), Some(Section::Library));
        tabs.step(-2);
        assert_eq!(tabs.open().section(), Some(Section::Home));
        assert_eq!(Tab::new(show(1)).section(), None);
    }

    fn desk() -> (Desk, u64) {
        let desk = Desk::default();
        let id = desk.main().id;
        (desk, id)
    }

    fn places(tabs: &Tabs) -> Vec<String> {
        tabs.list().iter().map(|tab| tab.entry().place.address()).collect()
    }

    fn row(count: i64) -> Tabs {
        let mut tabs = Tabs::new(Tab::new(show(1)));
        for id in 2..=count {
            tabs.add(show(id), false);
        }
        tabs
    }

    fn at(tabs: &Tabs, place: i64) -> u64 {
        tabs.list().iter().find(|tab| tab.entry().place == show(place)).map_or(0, |tab| tab.id)
    }

    fn order(tabs: &Tabs) -> Vec<i64> {
        let id = |tab: &Tab| if let Place::Show(id) = tab.entry().place { id } else { 0 };
        tabs.list().iter().map(id).collect()
    }

    fn sound(desk: &Desk) {
        assert!((1..=MOST_WINDOWS).contains(&desk.windows.len()));
        let mut ids = Vec::new();
        for tabs in &desk.windows {
            assert!(!tabs.list.is_empty() && tabs.list.len() <= MOST_TABS && tabs.open < tabs.list.len());
            assert!(tabs.list.is_sorted_by_key(|tab| !tab.pinned));
            assert!(tabs.shut.len() <= MOST_SHUT);
            let alive = tabs.alive();
            assert!(alive.len() <= ALIVE && alive[0] == tabs.entry().id);
            for tab in tabs.list.iter().chain(tabs.shut.iter().map(|shut| &shut.tab)) {
                assert!(tab.at < tab.entries.len() && tab.entries.len() <= MOST_ENTRIES);
                assert!(tab.entries.iter().all(|entry| !matches!(entry.place, Place::Watch(_))));
                ids.push(tab.id);
                ids.extend(tab.entries.iter().map(|entry| entry.id));
            }
        }
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), count);
        assert!(desk.video.as_ref().is_none_or(|video| desk.window(video.window).is_some()));
    }

    #[test]
    fn back_and_forward_keep_every_page_as_it_was() {
        let mut tabs = row(1);
        let first = tabs.entry().id;
        let Some(entry) = tabs.entry_mut(first) else { panic!() };
        entry.scroll = Scroll { row: 40, offset: 12.5 };
        assert!(entry.keep("folds", "cast,music") && !entry.keep("folds", "cast,music"));
        assert!(!tabs.go(show(1)));
        assert!(tabs.go(show(2)) && tabs.go(show(3)));
        let behind: Vec<_> = tabs.open().behind().map(|(by, entry)| (by, entry.place.clone())).collect();
        assert_eq!(behind, [(-1, show(2)), (-2, show(1))]);
        assert!(tabs.step(-2) && !tabs.step(-1));
        assert_eq!((tabs.entry().id, tabs.entry().scroll.row, tabs.entry().note("folds")), (first, 40, "cast,music"));
        assert_eq!(tabs.open().ahead().map(|(by, _)| by).collect::<Vec<_>>(), [1, 2]);
        assert!(tabs.step(1) && tabs.go(show(9)));
        assert!(!tabs.step(1));
        assert_eq!(tabs.open().entries.len(), 3);
        for id in 10..200 {
            tabs.go(show(id));
        }
        assert_eq!((tabs.open().entries.len(), &tabs.entry().place), (MOST_ENTRIES, &show(199)));
    }

    #[test]
    fn typing_stays_one_step_and_a_filter_is_its_own() {
        let mut tabs = row(1);
        let browse = |address: &str| Place::read(address).unwrap_or(Place::Home);
        tabs.go(Section::Browse.place());
        let id = tabs.entry().id;
        for text in ["fr", "fri", "frieren"] {
            assert!(tabs.change(browse(&format!("/browse?q={text}"))));
        }
        assert_eq!((tabs.entry().id, tabs.open().entries.len()), (id, 2));
        assert!(tabs.change(browse("/browse?q=frieren&genres=Drama")));
        assert_eq!(tabs.open().entries.len(), 3);
        assert!(tabs.step(-1));
        assert_eq!(tabs.entry().title(), "frieren");
    }

    #[test]
    fn another_page_in_the_same_step_starts_clean() {
        let mut tabs = Tabs::new(Tab::new(Section::Library.place()));
        let list = tabs.entry().id;
        if let Some(entry) = tabs.entry_mut(list) {
            entry.scroll = Scroll { row: 400, offset: 3. };
            entry.keep("folds", "cast");
        }
        let history = Place::read("/history").unwrap_or(Place::Home);
        assert!(tabs.change(history.clone()) && tabs.entry().id != list);
        assert_eq!((tabs.open().entries.len(), &tabs.entry().place), (1, &history));
        assert_eq!((tabs.entry().scroll, tabs.entry().note("folds")), (Scroll::default(), ""));
    }

    #[test]
    fn tabs_nobody_looked_at_do_not_push_out_pages() {
        let mut tabs = row(1);
        for id in 2..=ALIVE_IN_TAB as i64 {
            tabs.go(show(id));
        }
        let own: Vec<u64> = tabs.open().entries.iter().rev().map(|entry| entry.id).collect();
        for id in 100..130 {
            tabs.add(show(id), false);
        }
        assert_eq!(tabs.alive()[..ALIVE_IN_TAB], own[..]);
    }

    #[test]
    fn a_new_tab_opens_beside_the_page_it_came_from() {
        let mut tabs = row(1);
        tabs.add(show(2), false);
        tabs.add(show(3), false);
        assert_eq!((order(&tabs), tabs.entry().place.clone()), (vec![1, 2, 3], show(1)));
        tabs.choose(at(&tabs, 2));
        tabs.add(show(4), false);
        tabs.add(show(5), true);
        assert_eq!((order(&tabs), tabs.entry().place.clone()), (vec![1, 2, 4, 5, 3], show(5)));
        assert!(tabs.close_open());
        assert_eq!(tabs.entry().place, show(2));
        tabs.blank();
        assert_eq!(order(&tabs), [1, 2, 4, 3, 0]);
        assert!(tabs.close_open());
        assert_eq!(tabs.entry().place, show(2));
        assert!(tabs.close_open());
        assert_eq!(tabs.entry().place, show(4));
        tabs.choose(at(&tabs, 3));
        assert!(tabs.close_open());
        assert_eq!(tabs.entry().place, show(4));
        assert!(tabs.close_open() && !tabs.close_open());
        assert_eq!(order(&tabs), [1]);
    }

    #[test]
    fn closed_tabs_come_back_where_they_were() {
        let mut tabs = row(4);
        let third = at(&tabs, 3);
        tabs.choose(third);
        tabs.go(show(30));
        assert!(tabs.close(third) && !tabs.close(third));
        tabs.close(at(&tabs, 1));
        assert_eq!(order(&tabs), [2, 4]);
        tabs.reopen();
        assert_eq!((order(&tabs), tabs.entry().place.clone()), (vec![1, 2, 4], show(1)));
        assert_eq!(tabs.reopen(), Some(third));
        assert_eq!(order(&tabs), [1, 2, 30, 4]);
        assert!(tabs.step(-1) && !tabs.can_reopen() && tabs.reopen().is_none());
        assert_eq!(tabs.close_others(third), 3);
        assert_eq!(tabs.reopen().map(|_| order(&tabs)), Some(vec![1, 3]));
        assert_eq!(tabs.close_others(0), 0);
    }

    #[test]
    fn pinned_tabs_stand_first_and_do_not_close_by_key() {
        let mut tabs = row(5);
        let (two, four) = (at(&tabs, 2), at(&tabs, 4));
        assert!(tabs.pin(four, true) && !tabs.pin(four, true) && tabs.pin(two, true));
        assert_eq!((order(&tabs), tabs.entry().place.clone()), (vec![4, 2, 1, 3, 5], show(1)));
        assert!(!tabs.shift(two, 1) && tabs.shift(two, -1));
        assert_eq!(order(&tabs), [2, 4, 1, 3, 5]);
        let five = at(&tabs, 5);
        assert!(tabs.move_to(five, 0));
        assert_eq!(order(&tabs), [2, 4, 5, 1, 3]);
        tabs.choose(four);
        assert!(tabs.close_open());
        assert_eq!((tabs.list().len(), tabs.entry().place.clone()), (5, show(5)));
        assert_eq!(tabs.close_others(four), 3);
        assert_eq!(order(&tabs), [2, 4]);
        assert!(!tabs.close_open());
        assert!(tabs.pin(two, false));
        assert_eq!(order(&tabs), [4, 2]);
        assert!(tabs.duplicate(four).is_some());
        assert_eq!((order(&tabs), tabs.open().pinned()), (vec![4, 4, 2], false));
    }

    #[test]
    fn keys_walk_through_the_tabs() {
        let mut tabs = row(4);
        assert!(tabs.choose_previous());
        assert_eq!(tabs.entry().place, show(4));
        assert!(tabs.choose_next());
        assert_eq!(tabs.entry().place, show(1));
        assert!(tabs.jump(3) && !tabs.jump(3) && !tabs.jump(7) && !tabs.jump(0) && tabs.jump(9));
        assert_eq!(tabs.entry().place, show(4));
        let mut one = row(1);
        assert!(!one.choose_next() && !one.choose_previous());
    }

    #[test]
    fn there_is_an_end_to_tabs_and_living_pages() {
        let mut tabs = row(MOST_TABS as i64 + 20);
        assert_eq!(tabs.list().len(), MOST_TABS);
        assert!(tabs.blank().is_none() && tabs.duplicate(tabs.open().id).is_none());
        for id in 100..120 {
            tabs.go(show(id));
        }
        let own: Vec<u64> = tabs.open().entries.iter().rev().take(ALIVE_IN_TAB).map(|entry| entry.id).collect();
        let alive = tabs.alive();
        assert_eq!((alive.len(), &alive[..ALIVE_IN_TAB]), (ALIVE, &own[..]));
        for id in tabs.list().iter().map(|tab| tab.id).collect::<Vec<_>>() {
            tabs.close(id);
        }
        assert_eq!((tabs.list().len(), tabs.shut.len()), (1, MOST_SHUT));
    }

    #[test]
    fn the_player_steps_aside_and_one_press_leaves_it() {
        let (mut desk, main) = desk();
        desk.open(main, show(1), How::Here);
        let page = desk.main().entry().id;
        assert_eq!(desk.open(main, Place::Watch(Watch::new(1, 1)), How::Here), Opened::Player);
        assert!(desk.covered(main) && desk.play_next(Watch::new(1, 2)) && desk.play_next(Watch::new(1, 3)));
        assert!(!desk.forward(main) && desk.back(main));
        assert_eq!(desk.main().entry().id, page);
        assert_eq!(desk.video().map(|v| (v.watch.episode, v.shape)), Some((3, Shape::Small)));
        assert!(desk.back(main));
        assert_eq!(desk.main().entry().place, Place::Home);
        assert!(desk.enlarge(main));
        desk.goes_on(false);
        assert!(desk.back(main) && desk.video().is_none());
        assert_eq!(desk.main().entry().place, Place::Home);
    }

    #[test]
    fn leaving_the_tab_leaves_the_player_too() {
        let (mut desk, main) = desk();
        let Opened::Tab(behind) = desk.open(main, Place::Watch(Watch::new(7, 4)), How::Behind) else { panic!() };
        assert!(desk.video().is_none());
        desk.play(main, Watch::new(1, 1));
        desk.open(main, show(8), How::Behind);
        assert!(desk.covered(main));
        assert_eq!(desk.turn(main, |tabs| tabs.choose(behind)), Some(true));
        assert_eq!(desk.main().entry().place, show(7));
        assert_eq!(desk.video().map(|video| video.shape), Some(Shape::Small));
        desk.play(main, Watch::new(7, 4));
        assert_eq!(desk.open(main, show(7), How::Here), Opened::Page);
        assert!(!desk.covered(main));
        assert_eq!(desk.open(main, show(7), How::Here), Opened::AlreadyHere);
        assert!(desk.shape(Shape::Own) && !desk.shape(Shape::Own));
        desk.play(main, Watch::new(7, 5));
        assert_eq!(desk.video().map(|video| video.shape), Some(Shape::Own));
        assert!(desk.back(main) || desk.main().open().behind().next().is_none());
        assert!(desk.stop().is_some() && !desk.play_next(Watch::new(1, 1)));
    }

    #[test]
    fn a_tab_gets_its_own_window_and_nothing_is_lost_when_that_closes() {
        let (mut desk, main) = desk();
        assert_eq!(desk.split(main, desk.main().open().id), None);
        let Opened::Tab(tab) = desk.open(main, show(5), How::Behind) else { panic!() };
        let Some(own) = desk.split(main, tab) else { panic!() };
        assert_eq!(desk.windows().len(), 2);
        desk.open(own, show(6), How::Behind);
        desk.turn(own, |tabs| tabs.pin(tab, true));
        desk.play(own, Watch::new(5, 1));
        assert!(desk.covered(own) && !desk.covered(main));
        assert!(desk.close_window(own) && !desk.close_window(own) && !desk.close_window(main));
        assert_eq!(places(desk.main()), ["/anime/5", "/"]);
        assert_eq!(desk.video().map(|v| (v.window, v.shape)), Some((main, Shape::Small)));
        desk.turn(main, |tabs| tabs.reopen());
        assert_eq!(places(desk.main()), ["/anime/5", "/", "/anime/6"]);
        sound(&desk);
    }

    #[test]
    fn a_start_brings_pins_and_keeps_the_rest_within_reach() {
        let (mut desk, main) = desk();
        let Opened::Tab(five) = desk.open(main, show(5), How::Behind) else { panic!() };
        desk.open(main, Place::Library(Library::default()), How::Front);
        desk.turn(main, |tabs| tabs.pin(five, true));
        let text = desk.save();
        let (mut again, health) = Desk::read(&text, Keep::Pinned);
        assert_eq!((places(again.main()), health), (vec!["/anime/5".into(), "/".into()], Health::Fine));
        assert_eq!(again.main().entry().place, Place::Home);
        let main = again.main().id;
        again.turn(main, |tabs| tabs.reopen());
        assert_eq!(places(again.main()), ["/anime/5", "/", "/library"]);
        assert!(!again.main().can_reopen());
        let (all, _) = Desk::read(&text, Keep::All);
        assert_eq!(places(all.main()), places(desk.main()));
        assert_eq!(all.main().entry().place, desk.main().entry().place);
        assert_eq!(all.save(), text);
    }

    #[test]
    fn a_pinned_home_is_not_opened_twice() {
        let (mut desk, main) = desk();
        let home = desk.main().open().id;
        desk.turn(main, |tabs| tabs.pin(home, true));
        let (again, _) = Desk::read(&desk.save(), Keep::Pinned);
        assert_eq!((places(again.main()), again.main().open().pinned()), (vec!["/".into()], true));
    }

    #[test]
    fn scroll_names_and_notes_are_saved_near_the_open_page() {
        let (mut desk, main) = desk();
        for id in 1..=30 {
            desk.open(main, show(id), How::Here);
        }
        desk.turn(main, |tabs| tabs.step(-5));
        let id = desk.main().entry().id;
        desk.turn(main, |tabs| {
            if let Some(entry) = tabs.entry_mut(id) {
                (entry.name, entry.cover) = ("Frieren".into(), "https://x/y.jpg".into());
                entry.scroll = Scroll { row: 7, offset: -3.25 };
                entry.keep("order", "newest");
            }
        });
        let (again, _) = Desk::read(&desk.save(), Keep::All);
        let entry = again.main().entry();
        assert_eq!(
            (entry.title(), entry.place.clone(), entry.cover.as_str()),
            ("Frieren".into(), show(25), "https://x/y.jpg")
        );
        assert_eq!((entry.scroll, entry.note("order")), (Scroll { row: 7, offset: -3.25 }, "newest"));
        assert_eq!((again.main().open().behind().count(), again.main().open().ahead().count()), (7, 2));
    }

    #[test]
    fn broken_and_newer_files_do_no_harm() {
        for text in ["", "{", "null", "[]", "{}", "\u{0}", r#"{"windows":5}"#, r#"{"version":1,"windows":[]}"#] {
            let (desk, health) = Desk::read(text, Keep::All);
            assert_eq!((places(desk.main()), health), (vec!["/".into()], Health::Broken), "{text}");
        }
        let newer = r#"{"version":9,"extra":{},"windows":[{"open":2,"tabs":[
            {"entries":[{"place":"/hologram/4"}]},
            {"pinned":"yes","at":99,"entries":[{"place":"/anime/1","row":-4,"offset":"x","notes":[1]},{"place":7}]},
            {"pinned":true,"at":1,"entries":[{"place":"/moon"},{"place":"/anime/2","row":1e40,"notes":{"a":1}}]},
            {"at":0,"entries":[{"place":"/watch/1/2"}]},
            5]}]}"#;
        let (desk, health) = Desk::read(newer, Keep::All);
        assert_eq!((places(desk.main()), health), (vec!["/anime/2".into(), "/anime/1".into()], Health::Newer));
        assert_eq!(desk.main().entry().place, show(2));
        sound(&desk);
        let deep = "[".repeat(100_000);
        assert_eq!(Desk::read(&deep, Keep::All).1, Health::Broken);
        let tab = r#"{"entries":[{"place":"/anime/3"}]}"#;
        let many = format!(r#"{{"version":1,"windows":[{{"tabs":[{}]}}]}}"#, vec![tab; 5000].join(","));
        assert_eq!(Desk::read(&many, Keep::All).0.main().list().len(), MOST_TABS);
        assert_eq!(Desk::read(&many, Keep::Pinned).0.main().shut.len(), MOST_SHUT);
    }

    #[test]
    fn the_file_survives_and_a_bad_one_is_put_aside() {
        let folder = std::env::temp_dir().join(format!("yoru-tabs-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("tabs.json");
        assert_eq!(Desk::load(&file, Keep::All).1, Health::Fine);
        let (mut desk, main) = desk();
        desk.open(main, show(3), How::Front);
        desk.store(&file).unwrap();
        desk.store(&file).unwrap();
        let (again, health) = Desk::load(&file, Keep::All);
        assert_eq!((again.save(), health), (desk.save(), Health::Fine));
        assert!(!beside(&file, "new").exists() && !beside(&file, "old").exists());
        std::fs::write(&file, &desk.save()[..40]).unwrap();
        assert_eq!(Desk::load(&file, Keep::All).1, Health::Broken);
        assert_eq!(std::fs::read(beside(&file, "old")).unwrap(), &desk.save().as_bytes()[..40]);
        assert_eq!(Desk::load(&folder, Keep::All).1, Health::Broken);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn any_order_of_presses_keeps_it_sound() {
        let mut seed = 7u64;
        let mut roll = |most: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % most.max(1)
        };
        let mut desk = Desk::default();
        for turn in 0..30_000 {
            let window = desk.windows[roll(desk.windows.len())].id;
            let tabs = desk.window(window).map_or(&[][..], Tabs::list);
            let tab = tabs[roll(tabs.len())].id;
            let place = match roll(4) {
                0 => Section::ALL[roll(6)].place(),
                1 => Place::Watch(Watch::new(roll(50) as i64 + 1, 1)),
                _ => show(roll(50) as i64 + 1),
            };
            let how = [How::Here, How::Behind, How::Front][roll(3)];
            let number = roll(12);
            match roll(22) {
                0..=4 => drop(desk.open(window, place, how)),
                5 => drop(desk.back(window)),
                6 => drop(desk.forward(window)),
                7 => drop(desk.turn(window, |tabs| tabs.close(tab))),
                8 => drop(desk.turn(window, Tabs::close_open)),
                9 => drop(desk.turn(window, Tabs::reopen)),
                10 => drop(desk.turn(window, |tabs| tabs.pin(tab, number > 5))),
                11 => drop(desk.turn(window, |tabs| tabs.move_to(tab, number))),
                12 => drop(desk.turn(window, |tabs| tabs.shift(tab, number as isize - 6))),
                13 => drop(desk.turn(window, |tabs| tabs.duplicate(tab))),
                14 => drop(desk.turn(window, |tabs| tabs.jump(number))),
                15 => drop(desk.turn(window, |tabs| tabs.step(number as isize - 6))),
                16 => drop(desk.split(window, tab)),
                17 => drop(desk.close_window(window)),
                18 => drop(desk.turn(window, Tabs::blank)),
                19 => desk.goes_on(number > 5),
                20 => drop(desk.shape([Shape::Full, Shape::Small, Shape::Own][roll(3)])),
                _ if number == 0 => drop(desk.turn(window, |tabs| tabs.close_others(tab))),
                _ => drop(desk.enlarge(window)),
            }
            sound(&desk);
            if turn % 500 == 0 {
                let text = desk.save();
                let (again, health) = Desk::read(&text, Keep::All);
                assert_eq!((again.save(), health), (text.clone(), Health::Fine));
                sound(&again);
                sound(&Desk::read(&text, Keep::Pinned).0);
            }
        }
    }
}
