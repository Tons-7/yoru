mod deeds;
mod draw;
mod go;
mod rows;
mod shelf;

use std::time::Instant;

use gpui::prelude::*;
use gpui::{App, Context, Entity, FocusHandle, Focusable, ScrollHandle, SharedString, Task, Window};
use gpui_kit::component::input::{InputEvent, InputState};

pub use self::go::dropped;
use self::rows::{Around, Group, Row, What};
use self::shelf::{Shelf, shelf};
use crate::actions::{Show, clock};
use crate::nav;
use crate::pages::settings::{self, Ground, own};
use crate::parts::layers;
use crate::rules::search::{BOX_WAIT, forget, keeps_old_rows, long_enough, read_recent, remember};
use crate::server::browse::Wanted;
use crate::state::fetching::{BrowsePage, ContinueWatching, SearchMine, UpNext};
use crate::state::links::{Episodes, Magnet, Meaning, Site};
use crate::state::places::Place;
use crate::state::store::{self, Look, Watch, Why, watch};
use crate::state::tabs::How;

const WIDTH: f32 = 760.;
const FROM_AFAR: i64 = 8;
const RECENT: &str = "yoru.search.recent";
const HINT: &str = "Search shows, episodes, settings";

pub struct Search {
    layer: u64,
    words: Entity<InputState>,
    shelf: Entity<Shelf>,
    settings: Entity<Ground>,
    here: Option<i64>,
    next: Watch<UpNext>,
    resuming: Watch<ContinueWatching>,
    cards: Option<(String, Watch<BrowsePage>)>,
    named: Option<(String, Watch<BrowsePage>)>,
    saved: Option<Watch<SearchMine>>,
    wait: Task<()>,
    groups: Vec<Group>,
    at: Option<String>,
    chosen: bool,
    scroll: ScrollHandle,
    magnet: Option<Magnet>,
    doing: Option<Task<()>>,
    busy: Option<SharedString>,
    trouble: Option<(SharedString, What)>,
    pressed: Option<Instant>,
}

pub fn start(cx: &mut App) {
    let shelf = shelf(cx);
    shelf.update(cx, |shelf, cx| shelf.rest(true, cx));
}

fn place_here(window: &Window, cx: &App) -> Place {
    let yoru = nav::yoru(cx);
    let yoru = yoru.read(cx);
    yoru.tabs(yoru.window_of(window)).entry().place.clone()
}

pub fn open(window: &mut Window, cx: &mut App) {
    let text = if let Place::Browse(browse) = place_here(window, cx) { browse.wanted.text } else { String::new() };
    open_with(&text, window, cx);
}

pub fn turn(window: &mut Window, cx: &mut App) {
    if !layers::close_search(window, cx) {
        open(window, cx);
    }
}

pub fn open_link(link: &str, window: &mut Window, cx: &mut App) {
    let meaning = {
        let store = store::here(cx);
        Meaning::read(link, &[store.read(cx).yoru().base()])
    };
    match meaning {
        Meaning::Nothing => {}
        Meaning::Place(Place::Watch(watch)) => nav::play(watch, window, cx),
        Meaning::Place(place) => {
            nav::open(place, window, cx);
        }
        Meaning::Show(Site::AniList, show) => {
            nav::open(Place::Show(show), window, cx);
        }
        Meaning::Room(link) => crate::player::panels::start::join(link, window, cx),
        _ => open_with(link, window, cx),
    }
}

fn open_with(text: &str, window: &mut Window, cx: &mut App) {
    let search = cx.new(|cx| Search::new(text, window, cx));
    let id = layers::top("Search", search.clone(), WIDTH, window, cx);
    search.update(cx, |search, _| search.layer = id);
    let shelf = shelf(cx);
    shelf.update(cx, |shelf, cx| shelf.rest(false, cx));
    layers::when_closed(id, move |_, cx| shelf.update(cx, |shelf, cx| shelf.rest(true, cx)), window, cx);
}

impl Focusable for Search {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.words.focus_handle(cx)
    }
}

impl Search {
    fn new(text: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let words = cx.new(|cx| InputState::new(window, cx).placeholder(HINT));
        cx.subscribe_in(&words, window, |search, _, event: &InputEvent, window, cx| match event {
            InputEvent::Change => search.typing(window, cx),
            InputEvent::PressEnter { secondary, shift } => search.enter(*secondary, *shift, window, cx),
            _ => {}
        })
        .detach();
        let shelf = shelf(cx);
        cx.observe(&shelf, |_, _, cx| cx.notify()).detach();
        let settings = settings::ground(cx);
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let here = rows::show_here(&place_here(window, cx));
        let mut search = Self {
            layer: 0,
            words,
            shelf,
            settings,
            here,
            next: watch(UpNext, cx),
            resuming: watch(ContinueWatching, cx),
            cards: None,
            named: None,
            saved: None,
            wait: Task::ready(()),
            groups: Vec::new(),
            at: None,
            chosen: false,
            scroll: ScrollHandle::new(),
            magnet: None,
            doing: None,
            busy: None,
            trouble: None,
            pressed: None,
        };
        if !text.is_empty() {
            search.fill(text, window, cx);
            search.words.update(cx, |words, cx| words.select_all(window, cx));
        }
        search
    }

    fn typed(&self, cx: &App) -> String {
        self.words.read(cx).value().trim().to_string()
    }

    fn fill(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = text.to_string();
        self.words.update(cx, |words, cx| {
            words.set_value(text, window, cx);
            words.focus(window, cx);
        });
        self.typing(window, cx);
    }

    fn typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pressed = Some(Instant::now());
        (self.at, self.chosen) = (None, false);
        (self.doing, self.busy, self.trouble) = (None, None, None);
        self.scroll.set_offset(gpui::Point::default());
        let words = self.wanted(cx);
        let typed = words.clone().unwrap_or_else(|| self.typed(cx));
        if self.cards.as_ref().is_some_and(|(asked, _)| !keeps_old_rows(asked, &typed)) {
            (self.cards, self.saved) = (None, None);
        }
        let asks = words.filter(|words| self.cards.as_ref().is_none_or(|(asked, _)| asked != words));
        self.wait = match asks {
            Some(words) => cx.spawn_in(window, async move |search, cx| {
                cx.background_executor().timer(BOX_WAIT).await;
                search.update(cx, |search, cx| search.ask_afar(words, cx)).ok();
            }),
            None => Task::ready(()),
        };
        cx.notify();
    }

    fn wanted(&self, cx: &App) -> Option<String> {
        match self.meaning(&self.typed(cx), cx) {
            Meaning::Search(words) => Some(words).filter(|words| long_enough(words)),
            _ => None,
        }
    }

    fn meaning(&self, typed: &str, cx: &App) -> Meaning {
        let store = store::here(cx);
        Meaning::read(typed, &[store.read(cx).yoru().base()])
    }

    fn ask_afar(&mut self, typed: String, cx: &mut Context<Self>) {
        let wanted = Wanted { text: typed.clone(), ..Wanted::default() };
        let ask = BrowsePage(wanted, 1, FROM_AFAR);
        self.saved = None;
        match &mut self.cards {
            Some((asked, cards)) => {
                *asked = typed;
                cards.turn(ask, cx);
            }
            None => self.cards = Some((typed, watch(ask, cx))),
        }
        cx.notify();
    }

    fn ask_again(&mut self, cx: &mut Context<Self>) {
        self.saved = None;
        if let Some((_, cards)) = &self.cards {
            cards.again(cx);
        }
        cx.notify();
    }

    fn recent(cx: &App) -> Vec<String> {
        read_recent(Some(own::get(RECENT, cx).as_str()).filter(|text| !text.is_empty()))
    }

    fn keep_recent(recent: &[String], cx: &mut App) {
        let text = if recent.is_empty() { String::new() } else { serde_json::json!(recent).to_string() };
        if let Err(words) = own::set(RECENT, &text, cx) {
            eprintln!("recent searches: {words}");
        }
    }

    fn remember(&self, cx: &mut App) {
        if let Some(words) = self.wanted(cx).filter(|_| self.magnet.is_none()) {
            Self::keep_recent(&remember(&Self::recent(cx), &words), cx);
        }
    }

    fn drop_recent(&mut self, text: Option<&str>, cx: &mut Context<Self>) {
        let left = text.map(|text| forget(&Self::recent(cx), text)).unwrap_or_default();
        Self::keep_recent(&left, cx);
        cx.notify();
    }

    fn up_next(&self, cx: &App) -> Option<(Show, i64, bool)> {
        if let Some(next) = self.next.data(cx).and_then(|list| list.first().cloned()) {
            return Some((Show::from(&next), next.episode, next.film));
        }
        let page = self.resuming.data(cx)?;
        let show = Show::from(page.items.first()?);
        let (episode, _) = show.play(&clock())?;
        let film = show.film();
        Some((show, episode, film))
    }

    fn ask_the_name(&mut self, typed: &str, cx: &mut Context<Self>) {
        let answer = self.cards.as_ref().filter(|(asked, _)| asked == typed).map(|(_, cards)| cards.look(cx));
        let name = match &answer {
            Some(Look::Shown(found)) => {
                let shelf = self.shelf.read(cx);
                rows::name_to_ask(typed, &found.items, |name| !shelf.find(name, 1).is_empty())
            }
            _ => {
                let name = Episodes::after_name(typed).map(|(name, _)| name);
                return self.named = self.named.take().filter(|(asked, _)| Some(asked) == name.as_ref());
            }
        };
        if self.named.as_ref().map(|(asked, _)| asked) != name.as_ref() {
            self.named = name.map(|name| {
                let wanted = Wanted { text: name.clone(), ..Wanted::default() };
                (name, watch(BrowsePage(wanted, 1, FROM_AFAR), cx))
            });
        }
    }

    pub(super) fn words_for_all(&self, typed: &str, cx: &App) -> String {
        let asked = self.cards.as_ref().filter(|(asked, _)| asked == typed);
        let none = asked.and_then(|(_, cards)| cards.data(cx)).is_some_and(|found| found.items.is_empty());
        let name = self.named.as_ref().filter(|_| none).map(|(name, _)| name.clone());
        name.unwrap_or_else(|| typed.to_string())
    }

    fn learn(&mut self, cx: &mut Context<Self>) {
        let raw = self.typed(cx);
        let meaning = self.meaning(&raw, cx);
        let typed = if let Meaning::Search(words) = &meaning { words.clone() } else { raw.clone() };
        self.ask_the_name(&typed, cx);
        let named = self.named.as_ref().map(|(_, cards)| cards.look(cx));
        let look = self.cards.as_ref().map(|(_, cards)| cards.look(cx));
        let failed = matches!(look, Some(Look::Failed(_) | Look::Away));
        if failed && self.saved.is_none() {
            self.saved = Some(watch(SearchMine(typed.clone(), FROM_AFAR), cx));
        }
        let old = matches!(look, Some(Look::Old(_, Why::Before)))
            || self.cards.as_ref().is_some_and(|(asked, _)| *asked != typed);
        let cards = look.as_ref().and_then(Look::data).cloned();
        let cards = match &named {
            Some(Look::Loading) if cards.as_ref().is_some_and(|found| found.items.is_empty()) => None,
            Some(Look::Shown(by_name)) if cards.as_ref().is_some_and(|found| found.items.is_empty()) => {
                Some(by_name.clone())
            }
            _ => cards,
        };
        let named = named.as_ref().and_then(Look::data).cloned();
        let see_all = self.words_for_all(&typed, cx);
        let saved = self.saved.as_ref().and_then(|saved| saved.data(cx));
        let saved_failed =
            self.saved.as_ref().is_some_and(|saved| matches!(saved.look(cx), Look::Failed(_) | Look::Away));
        let here = self.here.map(|id| Show::named(id, "", None).now(cx)).filter(|show| !show.title.is_empty());
        let queue = self.next.data(cx);
        let recent = Self::recent(cx);
        let around = Around {
            shelf: self.shelf.read(cx),
            settings: &self.settings,
            here: here.as_ref(),
            next: self.up_next(cx),
            recent: &recent,
            cards: cards.as_ref().map(|found| found.items.as_slice()),
            cards_old: old,
            named: named.as_ref().map(|found| found.items.as_slice()).unwrap_or_default(),
            see_all: &see_all,
            failed,
            saved: saved.as_ref().map(|list| list.as_slice()),
            saved_failed,
            queue: queue.as_ref().map(|list| list.as_slice()).unwrap_or_default(),
        };
        let groups = if self.magnet.is_some() {
            rows::for_magnet(&typed, &around)
        } else if typed.is_empty() {
            rows::nothing_typed(&around, cx)
        } else {
            rows::meant(&raw, &meaning).unwrap_or_else(|| rows::found(&typed, &around, cx))
        };
        self.groups = groups;
        self.keep_mark(&typed);
    }

    fn keep_mark(&mut self, typed: &str) {
        let there = |key: &String| self.list().any(|row| row.key == *key);
        if self.chosen && self.at.as_ref().is_some_and(there) {
            return;
        }
        let first = self.list().next().filter(|_| !typed.is_empty() || self.magnet.is_some());
        self.at = first.filter(|row| row.marks_itself()).map(|row| row.key.clone());
        self.chosen = false;
    }

    fn list(&self) -> impl Iterator<Item = &Row> {
        self.groups.iter().flat_map(|group| group.rows.iter())
    }

    fn marked(&self) -> Option<&Row> {
        self.list().find(|row| Some(&row.key) == self.at.as_ref())
    }

    fn mark(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.at.as_deref() != Some(key) {
            self.at = Some(key.into());
            cx.notify();
        }
        self.chosen = true;
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let keys: Vec<String> = self.list().map(|row| row.key.clone()).collect();
        let last = keys.len().saturating_sub(1);
        let to = match (keys.iter().position(|key| Some(key) == self.at.as_ref()), down) {
            (None, true) => 0,
            (None, false) => last,
            (Some(at), true) => (at + 1).min(last),
            (Some(at), false) => at.saturating_sub(1),
        };
        self.reach(keys.get(to).cloned(), cx);
    }

    fn step_group(&mut self, down: bool, cx: &mut Context<Self>) {
        let keys = |group: &Group| group.rows.iter().map(|row| row.key.clone()).collect::<Vec<_>>();
        let groups: Vec<Vec<String>> = self.groups.iter().map(keys).filter(|keys| !keys.is_empty()).collect();
        let place = |key: &String| {
            groups.iter().enumerate().find_map(|(at, keys)| Some((at, keys.iter().position(|own| own == key)?)))
        };
        let to = match (self.at.as_ref().and_then(place), down) {
            (None, _) => groups.first().and_then(|keys| keys.first()),
            (Some((at, _)), true) => {
                groups.get(at + 1).and_then(|keys| keys.first()).or(groups.last().and_then(|keys| keys.last()))
            }
            (Some((at, 0)), false) => groups.get(at.saturating_sub(1)).and_then(|keys| keys.first()),
            (Some((at, _)), false) => groups.get(at).and_then(|keys| keys.first()),
        };
        self.reach(to.cloned(), cx);
    }

    fn reach(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        let Some(key) = key else { return };
        let mut child = 0;
        'all: for group in &self.groups {
            child += usize::from(!group.title.is_empty());
            for row in &group.rows {
                if row.key == key {
                    break 'all;
                }
                child += 1;
            }
            child += usize::from(!group.note.is_empty());
        }
        let first = self.list().next().is_some_and(|row| row.key == key);
        self.scroll.scroll_to_item(if first { 0 } else { child });
        self.mark(&key, cx);
    }

    fn enter(&mut self, aside: bool, shift: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.learn(cx);
        let how = match (aside, shift) {
            (true, false) => How::Behind,
            (true, true) => How::Front,
            _ => How::Here,
        };
        let Some(what) = self.marked().map(|row| row.what.clone()) else {
            if let Some(setting) = rows::only_a_setting(&self.groups) {
                self.aside_of(&setting, how, window, cx);
            } else if self.magnet.is_none() && self.wanted(cx).is_some() {
                self.go(What::All, how, window, cx);
            }
            return;
        };
        if shift && !aside && self.play(&what, window, cx) {
            return;
        }
        self.go(what, how, window, cx);
    }

    fn across(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let words = self.words.read(cx);
        if !words.selected_range().is_empty() || words.cursor() < words.value().len() {
            return false;
        }
        let Some(what @ What::Setting { .. }) = self.marked().map(|row| row.what.clone()) else {
            return false;
        };
        self.aside_of(&what, How::Here, window, cx);
        true
    }
}
