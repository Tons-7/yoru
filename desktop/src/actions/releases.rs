use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Instant;

use futures::FutureExt as _;
use futures::channel::oneshot;
use gpui::prelude::*;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, Hsla, KeyDownEvent, ListAlignment,
    ListState, Role, SharedString, Task, Window, div, list, px,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::input::{MoveDown, MoveUp};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::Scrollbar;

use super::searched;
use super::things::Show;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::parts::button::{button, icon_button, spinner};
use crate::parts::controls::{field, notice, skeleton};
use crate::parts::settle::folds;
use crate::parts::{card, icon, layers, on_phone};
use crate::rules::storage::{
    ReleaseRow, Tone, found_words, nothing_words, pick_only_closes, picker_heading, read_search, release_row,
    search_button, searching_words, some_too_large,
};
use crate::server::downloads::TakeRelease;
use crate::server::episodes::{Audio, Releases, Search};
use crate::server::library::Pick;
use crate::server::live::Stale;
use crate::server::{Client, Fault, Reply, Trouble};
use crate::state::places::{Place, Settings, Tab, Watch};
use crate::state::store::{self, Change};
use crate::state::undo;

const WIDTH: f32 = 880.;
const TALLEST: f32 = 760.;
const LOWEST: f32 = 240.;
const FRAME: f32 = 92.;
const RING: f32 = 6.;
const HINT: &str = "Search, or paste a magnet";
const FIELD: &str = "Search the sites, or paste a magnet link";

type Took = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
type Auto = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Default)]
pub struct Choose {
    pub show: Show,
    pub episode: i64,
    pub season: i64,
    pub audio: Option<Audio>,
    pub current: String,
    pub download: bool,
    pub automatic: bool,
    pasted: String,
    took: Option<Took>,
    auto: Option<Auto>,
}

impl Choose {
    pub fn paste(self, link: impl Into<String>) -> Self {
        Self { pasted: link.into(), ..self }
    }

    pub fn play(show: &Show, episode: i64, season: i64) -> Self {
        Self { show: show.clone(), episode, season, ..Self::default() }
    }

    pub fn download(show: &Show, episode: i64, season: i64) -> Self {
        Self { download: true, ..Self::play(show, episode, season) }
    }

    pub fn audio(self, audio: Option<Audio>) -> Self {
        Self { audio, ..self }
    }

    pub fn current(self, hash: impl Into<String>, automatic: bool) -> Self {
        Self { current: hash.into(), automatic, ..self }
    }

    pub fn on_pick(self, took: impl Fn(&str, &str, &mut Window, &mut App) + 'static) -> Self {
        Self { took: Some(Rc::new(took)), ..self }
    }

    pub fn on_automatic(self, auto: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { auto: Some(Rc::new(auto)), automatic: true, ..self }
    }

    fn take(&self, hash: &str, title: &str, window: &mut Window, cx: &mut App) {
        if let Some(took) = &self.took {
            return took(hash, title, window, cx);
        }
        if self.download {
            return fetch(self, hash, title, cx);
        }
        let watch = Watch { release: hash.into(), ..Watch::new(self.show.id, self.episode) };
        nav::play(watch, window, cx);
    }

    fn back_to_automatic(&self, window: &mut Window, cx: &mut App) {
        if let Some(auto) = &self.auto {
            return auto(window, cx);
        }
        let (id, episode, here) = (self.show.id, self.episode, window.window_handle());
        Change::new(move |yoru: &Client| yoru.play_automatic(id, episode))
            .failing("Couldn't go back to automatic")
            .then(move |(), cx| {
                here.update(cx, |_, window, cx| nav::play(Watch::new(id, episode), window, cx)).ok();
            })
            .send(cx);
    }

    fn asked(&self) -> searched::Asked {
        searched::Asked { show: self.show.id, episode: self.episode, season: self.season, audio: self.audio }
    }

    fn verb(&self) -> &'static str {
        if self.download { "Download" } else { "Use this" }
    }
}

fn fetch(choose: &Choose, hash: &str, title: &str, cx: &mut App) {
    let pick = Pick { anime_id: choose.show.id, episode: choose.episode };
    let take = TakeRelease { season: choose.season, ..TakeRelease::of(pick, hash, title) };
    let (film, title_of) = (choose.show.film(), &choose.show.title);
    let whose = if film { title_of.clone() } else { format!("episode {} of {title_of}", choose.episode) };
    let words = format!("Downloading the release you picked for {whose}");
    Change::new(move |yoru: &Client| yoru.download_release(&take))
        .in_line("downloads")
        .makes_old(Stale::after_download_change())
        .failing("Couldn't change the release")
        .then(move |_, cx| {
            undo::say(words.clone(), cx);
        })
        .send(cx);
}

pub fn choose_release(choose: Choose, window: &mut Window, cx: &mut App) -> u64 {
    let picker = cx.new(|cx| Picker::new(choose, window, cx));
    let id = layers::dialog("Choose a release", picker.clone(), WIDTH, window, cx);
    picker.update(cx, |picker, _| picker.layer = id);
    id
}

fn ask_sites(yoru: Client, choose: &Choose, search: Search) -> oneshot::Receiver<Reply<Releases>> {
    let (tell, told) = oneshot::channel();
    let (id, episode, season, audio) = (choose.show.id, choose.episode, choose.season, choose.audio);
    let work = move || drop(tell.send(yoru.releases(id, episode, season, audio, &search)));
    if let Err(error) = std::thread::Builder::new().name("release search".into()).spawn(work) {
        eprintln!("no thread for the release search: {error}");
    }
    told
}

struct Picker {
    choose: Choose,
    layer: u64,
    typed: Entity<InputState>,
    asked: Search,
    answer: Option<Reply<Releases>>,
    usual: Option<(Releases, Instant)>,
    rows: Vec<ReleaseRow>,
    best: Option<usize>,
    uses: Vec<FocusHandle>,
    why: BTreeSet<usize>,
    notes: BTreeSet<usize>,
    lines: ListState,
    seen: Option<usize>,
    search: Option<Task<()>>,
    since: Instant,
    begun: Instant,
}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.typed.focus_handle(cx)
    }
}

impl Picker {
    fn new(choose: Choose, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let typed = cx.new(|cx| InputState::new(window, cx).placeholder(HINT));
        let asked = read_search(&choose.pasted);
        if asked != Search::Usual {
            typed.update(cx, |typed, cx| typed.set_value(choose.pasted.clone(), window, cx));
        }
        cx.subscribe_in(&typed, window, |picker, _, event: &InputEvent, _, cx| match event {
            InputEvent::PressEnter { .. } => picker.press_search(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        })
        .detach();
        let mut picker = Self {
            choose,
            layer: 0,
            typed,
            asked,
            answer: None,
            usual: None,
            rows: Vec::new(),
            best: None,
            uses: Vec::new(),
            why: BTreeSet::new(),
            notes: BTreeSet::new(),
            lines: ListState::new(0, ListAlignment::Top, px(600.)),
            seen: None,
            search: None,
            since: Instant::now(),
            begun: Instant::now(),
        };
        picker.look_up(false, cx);
        picker
    }

    fn found(&self) -> Option<&Releases> {
        self.answer.as_ref()?.as_ref().ok()
    }

    fn look_up(&mut self, fresh: bool, cx: &mut Context<Self>) {
        let yoru = store::here(cx).read(cx).yoru().clone();
        let ask = || ask_sites(yoru, &self.choose, self.asked.clone());
        let search = match self.asked {
            Search::Usual => searched::search(self.choose.asked(), fresh, ask, cx),
            _ => searched::Search { told: ask().shared(), at: Instant::now() },
        };
        self.begun = search.at;
        if let Some(reply) = search.answer() {
            return self.told(reply, cx);
        }
        let told = search.told;
        self.search = Some(cx.spawn(async move |picker, cx| {
            let nothing = || Err(Fault::words(Trouble::Failed, "The search did not start."));
            let reply = told.await.unwrap_or_else(|_| nothing());
            picker.update(cx, |picker, cx| picker.told(reply, cx)).ok();
        }));
        cx.notify();
    }

    fn told(&mut self, reply: Reply<Releases>, cx: &mut Context<Self>) {
        self.search = None;
        if let (Err(fault), Some(_)) = (&reply, self.found()) {
            undo::say(fault.words.clone(), cx);
            return cx.notify();
        }
        self.since = self.begun;
        if let (Search::Usual, Ok(found)) = (&self.asked, &reply) {
            self.usual = Some((found.clone(), self.since));
        }
        self.show(Some(reply), cx);
    }

    fn show(&mut self, answer: Option<Reply<Releases>>, cx: &mut Context<Self>) {
        self.answer = answer;
        (self.rows, self.best) = self.found().map(|found| rows_of(found, &self.choose)).unwrap_or_default();
        self.why.clear();
        self.notes.clear();
        self.seen = None;
        self.uses = self.rows.iter().map(|_| cx.focus_handle()).collect();
        self.lines.reset(0);
        self.lines.splice_focusable(0..0, self.uses.iter().cloned().map(Some));
        cx.notify();
    }

    fn press_search(&mut self, cx: &mut Context<Self>) {
        let typed = self.typed.read(cx).value();
        if self.search.is_some() || !search_button(&typed, &self.asked).1 {
            return;
        }
        let next = read_search(&typed);
        if next == Search::Usual && self.asked != Search::Usual {
            return self.back_to_found(cx);
        }
        if next != self.asked {
            self.asked = next;
            self.show(None, cx);
        }
        self.look_up(true, cx);
    }

    fn again(&mut self, cx: &mut Context<Self>) {
        if self.search.is_none() {
            self.look_up(true, cx);
        }
    }

    fn back_to_found(&mut self, cx: &mut Context<Self>) {
        self.asked = Search::Usual;
        self.search = None;
        let known = self.usual.clone();
        let missing = known.is_none();
        self.since = known.as_ref().map_or(self.since, |(_, since)| *since);
        self.show(known.map(|(found, _)| Ok(found)), cx);
        if missing {
            self.look_up(false, cx);
        }
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.typed.update(cx, |typed, cx| {
            typed.set_value("", window, cx);
            typed.focus(window, cx);
        });
        self.back_to_found(cx);
    }

    fn pick(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(at) else { return };
        let only_closes = pick_only_closes(row, self.choose.download);
        let Some(release) = self.found().and_then(|found| found.results.get(at)) else { return };
        let (hash, title) = (release.torrent.info_hash.clone(), release.torrent.title.clone());
        let choose = self.choose.clone();
        self.close_and(window, cx, move |window, cx| {
            if !only_closes {
                choose.take(&hash, &title, window, cx);
            }
        });
    }

    fn close_and(&self, window: &mut Window, cx: &mut App, run: impl FnOnce(&mut Window, &mut App) + 'static) {
        let layer = self.layer;
        window.defer(cx, move |window, cx| {
            layers::close_one(layer, window, cx);
            run(window, cx);
        });
    }

    fn open_limit(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_and(window, cx, |window, cx| {
            let limit = Settings { text: "largest".into(), ..Settings::on(Tab::Quality) };
            nav::open(Place::Settings(limit), window, cx);
        });
    }

    fn on_row(&self, window: &Window) -> Option<usize> {
        self.uses.iter().position(|own| own.is_focused(window))
    }

    fn step(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.uses.len().saturating_sub(1);
        match self.on_row(window) {
            None if down => self.go(self.seen.unwrap_or(0), window, cx),
            None => {}
            Some(0) if !down => {
                let typed = self.typed.focus_handle(cx);
                typed.focus(window, cx);
            }
            Some(at) if down => self.go((at + 1).min(last), window, cx),
            Some(at) => self.go(at - 1, window, cx),
        }
    }

    fn go(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(own) = self.uses.get(to).cloned() else { return };
        self.seen = Some(to);
        self.lines.scroll_to_reveal_item(to);
        own.focus(window, cx);
        cx.notify();
    }

    fn press(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "down" => self.step(true, window, cx),
            "up" => self.step(false, window, cx),
            "home" if self.on_row(window).is_some() => self.go(0, window, cx),
            "end" if self.on_row(window).is_some() => self.go(self.uses.len().saturating_sub(1), window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn follow_focus(&mut self, window: &Window) {
        let at = self.on_row(window).filter(|at| self.seen != Some(*at));
        if let Some(at) = at {
            self.seen = Some(at);
            self.lines.scroll_to_reveal_item(at);
        }
    }

    fn head(&self, look: &Look, cx: &Context<Self>) -> impl IntoElement + use<> {
        let typed = self.typed.read(cx).value();
        let (words, works) = search_button(&typed, &self.asked);
        let off = (!works || self.search.is_some()).then(SharedString::default);
        let search = if on_phone() {
            let sign = if typed.trim().is_empty() { "refresh-cw" } else { "search" };
            icon_button("search", sign, words).backed()
        } else {
            button("search", words)
        };
        let search = search.off(off).on_click(cx.listener(|picker, _, _, cx| picker.press_search(cx)));
        let back = cx.listener(|picker, _: &ClickEvent, window, cx| {
            let choose = picker.choose.clone();
            picker.close_and(window, cx, move |window, cx| choose.back_to_automatic(window, cx));
        });
        let heading = picker_heading(self.choose.episode, self.choose.show.film(), self.choose.download);
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap(u(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_x(u(12.))
                    .child(div().flex_1().min_w(u(260.)).body_words().text_color(look.muted).child(heading))
                    .when(self.choose.automatic, |all| {
                        all.child(button("back-to-automatic", "Back to automatic").icon("rotate-ccw").on_click(back))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(u(8.))
                    .child(div().flex_1().min_w_0().child(field("typed", &self.typed, FIELD).search()))
                    .child(search),
            )
    }

    fn state_line(&self, look: &Look) -> Option<impl IntoElement + use<>> {
        let words: SharedString = match (&self.search, self.found()) {
            (Some(_), _) => searching_words(&self.asked).into(),
            (None, Some(found)) if !found.results.is_empty() => {
                found_words(found, self.since.elapsed().as_secs() / 60).into()
            }
            _ => return None,
        };
        let turning = self.search.is_some().then(|| spinner("searching", 16., look.muted));
        Some(
            div()
                .id("state")
                .role(Role::Status)
                .aria_label(words.clone())
                .flex_none()
                .min_h(u(24.))
                .flex()
                .items_center()
                .gap(u(8.))
                .small_words()
                .text_color(look.muted)
                .children(turning)
                .child(div().flex_1().min_w_0().child(words))
                .test_support(),
        )
    }

    fn body(&self, look: &Look, cx: &Context<Self>) -> AnyElement {
        let waiting = || skeleton("waiting").rows(72., (0., 0.), 9).cards(64.).into_any_element();
        match &self.answer {
            None => waiting(),
            Some(Err(_)) if self.search.is_some() => waiting(),
            Some(Err(fault)) => {
                let again = button("try-again", "Try again").on_click(cx.listener(|picker, _, _, cx| picker.again(cx)));
                let told = notice("failed", card::Tone::Bad, fault.words.clone()).icon("circle-alert");
                if fault.status == 400 { told } else { told.button(again) }.into_any_element()
            }
            Some(Ok(found)) if found.results.is_empty() => self.nothing(found, look, cx),
            Some(Ok(_)) => div()
                .id("releases")
                .role(Role::List)
                .aria_label("Releases")
                .relative()
                .h_full()
                .ml(u(-RING))
                .child(list(self.lines.clone(), cx.processor(Self::row)).size_full())
                .child(Scrollbar::vertical(&self.lines))
                .into_any_element(),
        }
    }

    fn nothing(&self, found: &Releases, look: &Look, cx: &Context<Self>) -> AnyElement {
        let (said, problem) = nothing_words(&self.asked, found);
        let busy = self.search.is_some();
        let words = if busy { "Searching…" } else { "Search again" };
        let again = button("search-again", words)
            .off(busy.then(SharedString::default))
            .on_click(cx.listener(|picker, _, _, cx| picker.again(cx)));
        let back = button("back-to-found", "Back to the found releases")
            .on_click(cx.listener(|picker, _, window, cx| picker.clear(window, cx)));
        div()
            .id("nothing")
            .role(Role::Status)
            .aria_label(said.clone())
            .pt(u(24.))
            .flex()
            .flex_col()
            .items_start()
            .gap(u(8.))
            .child(icon("search").size(u(32.)).text_color(look.muted))
            .child(div().strong_words().text_color(look.text).child(said))
            .when(!problem.is_empty(), |all| all.child(div().body_words().text_color(look.wait).child(problem)))
            .child(
                div()
                    .pt(u(8.))
                    .flex()
                    .flex_wrap()
                    .gap(u(8.))
                    .child(again)
                    .when(self.asked != Search::Usual, |all| all.child(back)),
            )
            .test_support()
            .into_any_element()
    }

    fn row(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let (Some(row), Some(focus)) = (self.rows.get(at).cloned(), self.uses.get(at)) else {
            return div().into_any_element();
        };
        let best = self.best == Some(at);
        let use_it = button("use", self.choose.verb())
            .name(format!("{}: {}", self.choose.verb(), row.name))
            .focus(focus)
            .on_click(cx.listener(move |picker, _, window, cx| picker.pick(at, window, cx)));
        let use_it = if best { use_it.main() } else { use_it };
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(u(4.))
            .when(row.blocked, |all| all.opacity(0.6))
            .child(div().body_words().text_color(look.text).line_clamp(2).text_ellipsis().child(row.name.clone()))
            .child(facts(&row, &look))
            .children(badges(&row, best, &look));
        let edge = if row.current { look.accent } else { look.line };
        let inner = div()
            .id(("release", at))
            .role(Role::ListItem)
            .aria_label(row.name.clone())
            .min_h(u(72.))
            .w_full()
            .pl(u(16.))
            .pr(u(12.))
            .py(u(8.))
            .flex()
            .flex_col()
            .rounded(u(12.))
            .bg(if row.current { look.tint } else { look.card })
            .when(row.current || look.outline > 0., |all| all.border_1().border_color(edge))
            .child(div().flex().items_center().gap(u(16.)).child(words).child(use_it))
            .children(self.more(at, &row, &look, cx))
            .test_support();
        div().w_full().pb(u(6.)).pl(u(RING)).pr(u(14.)).child(inner).into_any_element()
    }

    fn turn(&mut self, at: usize, why: bool, cx: &mut Context<Self>) {
        let open = if why { &mut self.why } else { &mut self.notes };
        if !open.remove(&at) {
            open.insert(at);
        }
        self.lines.remeasure_items(at..at + 1);
        cx.notify();
    }

    fn links(&self, at: usize, row: &ReleaseRow, cx: &Context<Self>) -> Vec<AnyElement> {
        let (why, all_notes) = (self.why.contains(&at), self.notes.contains(&at));
        let mut links = Vec::new();
        if !row.reasons.is_empty() {
            let turn = cx.listener(move |picker, _: &ClickEvent, _, cx| picker.turn(at, true, cx));
            let words = if why { "Hide why" } else { "Why this rank" };
            links.push(button("why", words).plain().opens(why).on_click(turn).into_any_element());
        }
        if row.long_notes {
            let turn = cx.listener(move |picker, _: &ClickEvent, _, cx| picker.turn(at, false, cx));
            let words = if all_notes { "Fewer notes" } else { "All notes" };
            links.push(button("notes", words).plain().opens(all_notes).on_click(turn).into_any_element());
        }
        for (own, (words, link)) in row.comparisons.iter().enumerate().filter(|(_, (_, link))| safe(link)) {
            let link = link.clone();
            let open = button(("compare", own), words.clone())
                .plain()
                .after("external-link")
                .tip("Opens in your browser")
                .on_click(move |_, _, cx| cx.open_url(&link));
            links.push(open.into_any_element());
        }
        links
    }

    fn more(&self, at: usize, row: &ReleaseRow, look: &Look, cx: &Context<Self>) -> Option<Div> {
        let (why, all_notes) = (self.why.contains(&at), self.notes.contains(&at));
        let links = self.links(at, row, cx);
        if links.is_empty() && row.notes.is_empty() {
            return None;
        }
        let small = || div().small_words().text_color(look.body);
        let reason = |words: &String| {
            div().flex().gap(u(8.)).child(div().text_color(look.quiet).child("•")).child(words.clone())
        };
        let reasons = why
            .then(|| small().pt(u(6.)).pb(u(4.)).flex().flex_col().gap(u(2.)).children(row.reasons.iter().map(reason)));
        let notes = (!row.notes.is_empty()).then(|| {
            let notes = small().pt(u(4.)).child(row.notes.clone());
            if row.long_notes && !all_notes { notes.line_clamp(2).text_ellipsis() } else { notes }
        });
        Some(
            div()
                .flex()
                .flex_col()
                .children(notes)
                .child(div().ml(u(-16.)).flex().flex_wrap().children(links))
                .children(reasons),
        )
    }

    fn too_large(&self, look: &Look, cx: &Context<Self>) -> Option<Div> {
        self.found().filter(|found| some_too_large(found))?;
        let open = cx.listener(|picker, _: &ClickEvent, window, cx| picker.open_limit(window, cx));
        Some(
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .small_words()
                .text_color(look.muted)
                .child("Some are over the automatic size limit. Pick one here, or change the limit.")
                .child(button("change-limit", "Change the limit").plain().on_click(open)),
        )
    }
}

fn rows_of(found: &Releases, choose: &Choose) -> (Vec<ReleaseRow>, Option<usize>) {
    let rows = found.results.iter().map(|own| release_row(own, &choose.current, choose.download)).collect();
    let best = found.best.as_ref().map(|best| &best.torrent.info_hash);
    let best = best.and_then(|best| found.results.iter().position(|own| own.torrent.info_hash == *best));
    (rows, best)
}

fn safe(link: &str) -> bool {
    link.starts_with("https://")
}

fn facts(row: &ReleaseRow, look: &Look) -> Div {
    let mut parts: Vec<(Hsla, SharedString)> = Vec::new();
    if !row.group.is_empty() {
        parts.push((look.body, row.group.clone().into()));
    }
    parts.extend(row.facts.iter().map(|fact| (look.muted, fact.clone().into())));
    parts.push((if row.no_seeders { look.bad } else { look.muted }, row.seeders.clone().into()));
    let last = parts.len() - 1;
    let part = |(at, (ink, words)): (usize, (Hsla, SharedString))| {
        let dot = (at < last).then(|| div().text_color(look.quiet).child("·"));
        div().flex().gap(u(6.)).child(div().text_color(ink).child(words)).children(dot)
    };
    div().flex().flex_wrap().gap_x(u(6.)).small_words().children(parts.into_iter().enumerate().map(part))
}

fn chip(words: SharedString, ink: Hsla, look: &Look) -> Div {
    div()
        .h(u(22.))
        .px(u(8.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(u(6.))
        .bg(if look.plain { look.page } else { ink.opacity(0.14) })
        .when(look.plain, |all| all.border_1().border_color(ink))
        .tiny_words()
        .text_color(ink)
        .child(words)
}

fn badges(row: &ReleaseRow, best: bool, look: &Look) -> Option<Div> {
    if row.badges.is_empty() && !best {
        return None;
    }
    let ink = |tone: Tone| match tone {
        Tone::Accent => look.accent_text,
        Tone::Plain => look.muted,
        Tone::Caution => look.filler,
        Tone::Blocked => look.recap,
    };
    let own = best.then(|| chip("Yoru's pick".into(), look.accent_text, look));
    let rest: Vec<Div> = row.badges.iter().map(|(tone, words)| chip(words.clone().into(), ink(*tone), look)).collect();
    Some(div().flex().flex_wrap().gap(u(6.)).children(own).children(rest))
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_focus(window);
        let look = look::of(cx).clone();
        let one = window.rem_size() / 16.;
        let tall = (window.viewport_size().height * 0.85 - one * FRAME).min(one * TALLEST).max(one * LOWEST);
        div()
            .h(tall)
            .flex()
            .flex_col()
            .on_key_down(cx.listener(Self::press))
            .capture_action(cx.listener(|picker, _: &MoveDown, window, cx| {
                picker.step(true, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|picker, _: &MoveUp, window, cx| {
                picker.step(false, window, cx);
                cx.stop_propagation();
            }))
            .child(self.head(&look, cx))
            .child(folds("state-slot", 8., self.state_line(&look)).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .mt(u(8.))
                    .mx(u(-RING))
                    .px(u(RING))
                    .overflow_hidden()
                    .child(self.body(&look, cx)),
            )
            .child(folds("large-slot", 8., self.too_large(&look, cx)).flex_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::episodes::Release;

    fn release(hash: &str) -> Release {
        let mut release = Release { playable: true, ..Release::default() };
        release.torrent.info_hash = hash.into();
        release
    }

    #[test]
    fn the_pick_is_found_behind_a_pasted_one() {
        let found = Releases {
            results: vec![release("pasted"), release("best"), release("other")],
            best: Some(release("best")),
            ..Releases::default()
        };
        let choose = Choose::play(&Show::default(), 1, 0).current("other", true);
        let (rows, best) = rows_of(&found, &choose);
        assert_eq!(best, Some(1));
        assert_eq!(rows.iter().map(|row| row.current).collect::<Vec<_>>(), [false, false, true]);
        let none = Releases { best: None, ..found };
        assert_eq!(rows_of(&none, &choose).1, None);
    }

    #[test]
    fn only_secure_links_open() {
        assert!(safe("https://slow.pics/c/one"));
        assert!(!safe("http://slow.pics/c/one"));
        assert!(!safe("file:///C:/one"));
    }
}
