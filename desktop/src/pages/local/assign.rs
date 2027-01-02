use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Role, ScrollHandle,
    SharedString, Subscription, Task, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::list::no_numbers;
use crate::images::picture;
use crate::look::{self, Words, u};
use crate::parts::button::{button, spinner};
use crate::parts::controls::field;
use crate::parts::{TARGET, icon, ring_inside};
use crate::rules::library::{count_of, format_name};
use crate::rules::storage::{can_search, first_episode_text, folder_words, read_episode};
use crate::server::browse::Media;
use crate::server::fault::Fault;
use crate::server::library::{Folder, LocalFile, MatchBefore};
use crate::server::live::{Stale, Topic};
use crate::server::{Answer, Client, Reply};
use crate::state::fetching::{Ask, PrefsOf, SearchEverything};
use crate::state::store::{Change, Look, Watch, Why, watch};
use crate::state::undo;

const TYPED: Duration = Duration::from_millis(300);
const HITS: i64 = 8;
const HIT: f32 = 48.;
const SEEN: f32 = 5.;
const GAP: f32 = 8.;
const PAD: f32 = 12.;
const FIELD: f32 = 40.;
const NOTE: f32 = 20.;
const FOLDER: f32 = 48.;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FolderOf(i64, i64, i64);

impl Ask for FolderOf {
    type Got = Folder;

    fn load(&self, yoru: &Client) -> Reply<Answer<Folder>> {
        let value = yoru.local_folder(self.0, self.1, self.2)?;
        Ok(Answer { value, saved: None, refreshing: false, live: false })
    }

    fn topic(&self) -> Option<Topic> {
        Some(Topic::Local)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Busy {
    Save,
    Folder,
}

#[derive(Clone, Debug, PartialEq)]
struct Pick {
    id: i64,
    name: SharedString,
    cover: Option<SharedString>,
}

pub enum Over {
    Done,
    Left,
    Taller,
}

pub struct Assign {
    files: Vec<LocalFile>,
    prefs: Watch<PrefsOf>,
    term: Entity<InputState>,
    number: Entity<InputState>,
    typed: String,
    asked: String,
    wanted: Option<i64>,
    settled: Option<i64>,
    picked: Option<Pick>,
    hits: Option<Watch<SearchEverything>>,
    folder: Option<Watch<FolderOf>>,
    at: Option<usize>,
    busy: Option<Busy>,
    trouble: Option<(Busy, SharedString)>,
    scroll: ScrollHandle,
    focus: FocusHandle,
    typing: Task<()>,
    counting: Task<()>,
    tall: f32,
    _ears: [Subscription; 2],
}

impl EventEmitter<Over> for Assign {}

pub fn name_of(show: &Media, romaji: bool) -> String {
    let names =
        if romaji { [&show.title.romaji, &show.title.english] } else { [&show.title.english, &show.title.romaji] };
    let name = names.into_iter().find(|name| !name.is_empty());
    name.cloned().unwrap_or_else(|| format!("Anime {}", show.id))
}

fn facts(show: &Media) -> String {
    let format = if show.format.is_empty() { String::new() } else { format_name(Some(&show.format)) };
    let year = show.season_year.filter(|year| *year > 0).map(|year| year.to_string()).unwrap_or_default();
    let episodes = show
        .episodes
        .filter(|count| *count > 0)
        .map(|count| if count == 1 { "1 ep".into() } else { format!("{count} eps") })
        .unwrap_or_default();
    [format, year, episodes].into_iter().filter(|words| !words.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn stale() -> Stale {
    Stale::after_local_change()
}

fn send_all(yoru: &Client, to: &[(i64, i64, i64)]) -> Reply<()> {
    to.iter().try_for_each(|(file, show, episode)| yoru.assign_local(*file, *show, *episode))
}

fn matched_words(count: i64, name: &str) -> String {
    format!("Matched {} to {name}", count_of(count, "file"))
}

fn as_it_was(file: &LocalFile) -> MatchBefore {
    MatchBefore { id: file.id, anime_id: file.anime_id, episode: file.episode, confidence: file.confidence }
}

fn offer_undo(words: String, before: Vec<MatchBefore>, cx: &mut App) {
    let key = format!("local files {}", before.first().map_or(0, |file| file.id));
    let back = move |cx: &mut App| {
        Change::new(move |yoru| before.iter().try_for_each(|was| yoru.put_back_local(was)))
            .makes_old(stale())
            .failing("Couldn't put the match back")
            .send(cx);
    };
    undo::offer(words, &key, back, cx);
}

impl Assign {
    pub fn new(files: Vec<LocalFile>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let first = files.first().cloned().unwrap_or_default();
        let one = files.len() == 1;
        let guess = if one || files.iter().all(|file| file.parsed_title == first.parsed_title) {
            first.parsed_title.clone()
        } else {
            String::new()
        };
        let known = one && first.anime_id != 0;
        let episode = if one { first_episode_text(&first) } else { String::new() };
        let (shown, start) = (guess.clone(), episode.clone());
        let term = cx.new(|cx| InputState::new(window, cx).placeholder("Search for the show…").default_value(shown));
        term.update(cx, |term, cx| term.select_all(window, cx));
        let number = cx.new(|cx| InputState::new(window, cx).default_value(start));
        let typing = cx.subscribe_in(&term, window, |own: &mut Self, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => own.typed(cx),
            InputEvent::PressEnter { .. } => {}
            _ => {}
        });
        let counting = cx.subscribe_in(&number, window, |own: &mut Self, _, event: &InputEvent, _, cx| match event {
            InputEvent::Change => own.counted(cx),
            InputEvent::PressEnter { .. } => own.save(cx),
            _ => {}
        });
        let mut made = Self {
            prefs: watch(PrefsOf(0), cx),
            term,
            number,
            typed: guess.clone(),
            asked: String::new(),
            wanted: read_episode(&episode),
            settled: read_episode(&episode),
            picked: known.then(|| Pick {
                id: first.anime_id,
                name: if first.show_title.is_empty() {
                    format!("Anime {}", first.anime_id).into()
                } else {
                    first.show_title.clone().into()
                },
                cover: None,
            }),
            hits: None,
            folder: None,
            at: None,
            busy: None,
            trouble: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            typing: Task::ready(()),
            counting: Task::ready(()),
            tall: 0.,
            files,
            _ears: [typing, counting],
        };
        made.search(&guess, cx);
        made.look_in_folder(cx);
        made.tall = made.height(cx);
        made
    }

    pub fn land(&self, window: &mut Window, cx: &mut App) {
        let field = if self.picked.is_some() && self.one() { &self.number } else { &self.term };
        field.update(cx, |field, cx| field.focus(window, cx));
    }

    pub fn tall(&self) -> f32 {
        self.tall
    }

    pub fn is_for(&self, file: i64) -> bool {
        self.one() && self.files.first().is_some_and(|own| own.id == file)
    }

    fn one(&self) -> bool {
        self.files.len() == 1
    }

    fn romaji(&self, cx: &App) -> bool {
        self.prefs.data(cx).is_some_and(|prefs| prefs.word("display.titles") == "romaji")
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        self.typed = self.term.read(cx).value().to_string();
        self.at = None;
        cx.notify();
        self.typing = cx.spawn(async move |own, cx| {
            cx.background_executor().timer(TYPED).await;
            own.update(cx, |own, cx| {
                let text = own.typed.clone();
                own.search(&text, cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn search(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.trim();
        if text == self.asked {
            return;
        }
        self.asked = text.to_string();
        if !can_search(text) {
            self.hits = None;
            return;
        }
        let ask = SearchEverything(text.to_string(), HITS);
        match &mut self.hits {
            Some(hits) => hits.turn(ask, cx),
            None => self.hits = Some(watch(ask, cx)),
        }
    }

    fn counted(&mut self, cx: &mut Context<Self>) {
        self.wanted = read_episode(&self.number.read(cx).value());
        cx.notify();
        self.counting = cx.spawn(async move |own, cx| {
            cx.background_executor().timer(TYPED).await;
            own.update(cx, |own, cx| {
                own.settled = own.wanted;
                own.look_in_folder(cx);
                cx.notify();
            })
            .ok();
        });
    }

    fn look_in_folder(&mut self, cx: &mut Context<Self>) {
        let file = self.files.first().filter(|file| self.one() && !file.missing).map(|file| file.id);
        let wanted = match (file, &self.picked, self.settled) {
            (Some(file), Some(show), Some(episode)) => Some(FolderOf(file, show.id, episode)),
            _ => None,
        };
        match (wanted, &mut self.folder) {
            (None, folder) => *folder = None,
            (Some(ask), Some(folder)) => folder.turn(ask, cx),
            (Some(ask), None) => self.folder = Some(watch(ask, cx)),
        }
    }

    fn found(&self, cx: &App) -> Vec<Media> {
        let hits = self.hits.as_ref().filter(|_| self.picked.is_none());
        hits.and_then(|hits| hits.data(cx)).map(|all| all.to_vec()).unwrap_or_default()
    }

    fn pick(&mut self, show: &Media, window: &mut Window, cx: &mut Context<Self>) {
        let cover = [&show.cover_image.medium, &show.cover_image.large].into_iter().find(|url| !url.is_empty());
        let name = name_of(show, self.romaji(cx)).into();
        self.picked = Some(Pick { id: show.id, name, cover: cover.cloned().map(SharedString::from) });
        self.trouble = None;
        self.look_in_folder(cx);
        if self.one() {
            self.number.update(cx, |number, cx| number.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn change(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.picked = None;
        self.trouble = None;
        self.folder = None;
        self.term.update(cx, |term, cx| term.focus(window, cx));
        cx.notify();
    }

    fn start(&mut self, busy: Busy, cx: &mut Context<Self>) {
        self.busy = Some(busy);
        self.trouble = None;
        cx.notify();
    }

    fn failed(own: &gpui::WeakEntity<Self>, busy: Busy, fault: &Fault, cx: &mut App) {
        let words = SharedString::from(fault.words.clone());
        let _ = own.update(cx, |own, cx| {
            own.busy = None;
            own.trouble = Some((busy, words));
            cx.notify();
        });
    }

    fn write(&mut self, to: Vec<(i64, i64, i64)>, words: String, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.start(Busy::Save, cx);
        let before: Vec<_> = self.files.iter().map(as_it_was).collect();
        let (own, bad) = (cx.weak_entity(), cx.weak_entity());
        Change::new(move |yoru| send_all(yoru, &to))
            .makes_old(stale())
            .then(move |_, cx| {
                offer_undo(words.clone(), before.clone(), cx);
                let _ = own.update(cx, |_, cx| cx.emit(Over::Done));
            })
            .otherwise(move |fault, cx| Self::failed(&bad, Busy::Save, fault, cx))
            .send(cx);
    }

    fn may_save(&self) -> bool {
        self.picked.is_some() && self.busy.is_none() && (!self.one() || self.wanted.is_some())
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(show) = self.picked.clone().filter(|_| self.may_save()) else { return };
        let to = if self.one() {
            let episode = self.wanted.unwrap_or_default();
            self.files.iter().map(|file| (file.id, show.id, episode)).collect()
        } else {
            self.files.iter().map(|file| (file.id, show.id, file.episode)).collect()
        };
        self.write(to, matched_words(self.files.len() as i64, &show.name), cx);
    }

    fn not_this_show(&mut self, cx: &mut Context<Self>) {
        let to = self.files.iter().map(|file| (file.id, 0, 0)).collect();
        self.write(to, "Took the match away".into(), cx);
    }

    fn save_folder(&mut self, cx: &mut Context<Self>) {
        let (Some(show), Some(episode), Some(file)) = (self.picked.clone(), self.wanted, self.files.first()) else {
            return;
        };
        if self.busy.is_some() {
            return;
        }
        let file = file.id;
        self.start(Busy::Folder, cx);
        let (own, bad) = (cx.weak_entity(), cx.weak_entity());
        let name = show.name.clone();
        Change::new(move |yoru| yoru.assign_local_folder(file, show.id, episode))
            .makes_old(stale())
            .then(move |done: &Folder, cx| {
                let words = matched_words(done.files, &name);
                if done.before.is_empty() {
                    undo::say(words, cx);
                } else {
                    offer_undo(words, done.before.clone(), cx);
                }
                let _ = own.update(cx, |_, cx| cx.emit(Over::Done));
            })
            .otherwise(move |fault, cx| Self::failed(&bad, Busy::Folder, fault, cx))
            .send(cx);
    }

    fn folder_told(&self, cx: &App) -> Option<(String, bool)> {
        let look = self.folder.as_ref()?.look(cx);
        let old = matches!(look, Look::Old(_, Why::Before)) || self.wanted != self.settled;
        Some((folder_words(look.data()?)?, old))
    }

    fn searching(&self, cx: &App) -> Search {
        if self.picked.is_some() {
            return Search::Quiet;
        }
        if !can_search(&self.typed) {
            return if self.typed.trim().is_empty() { Search::Quiet } else { Search::TooShort };
        }
        let Some(hits) = &self.hits else { return Search::Waiting };
        match hits.look(cx) {
            Look::Loading => Search::Waiting,
            Look::Failed(_) | Look::Away => Search::Failed,
            other => match other.data().map(|all| all.len()) {
                Some(0) => Search::Nothing,
                Some(count) => Search::Found(count),
                None => Search::Waiting,
            },
        }
    }

    fn height(&self, cx: &App) -> f32 {
        let top = if self.picked.is_some() {
            HIT
        } else {
            TARGET
                + match self.searching(cx) {
                    Search::Quiet => 0.,
                    Search::TooShort | Search::Nothing => GAP + NOTE,
                    Search::Waiting => GAP + HIT,
                    Search::Failed => GAP + FIELD,
                    Search::Found(count) => GAP + (count as f32).min(SEEN) * HIT,
                }
        };
        let trouble = if self.trouble.is_some() { GAP + NOTE } else { 0. };
        let folder = if self.folder_told(cx).is_some() { GAP + 1. + FOLDER } else { 0. };
        let many = if self.one() || no_numbers(&self.files).is_none() { 0. } else { NOTE + GAP };
        PAD * 2. + top + GAP + FIELD + many + trouble + folder
    }

    fn answered(&self, cx: &App) -> bool {
        let before = |hits: &Watch<SearchEverything>| {
            let look = hits.look(cx);
            look.data().is_none() || matches!(look, Look::Old(_, Why::Before))
        };
        self.typed.trim() == self.asked && !self.hits.as_ref().is_some_and(before)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if event.keystroke.modifiers.modified() {
            return;
        }
        if key == "escape" {
            cx.stop_propagation();
            return cx.emit(Over::Left);
        }
        if !self.term.focus_handle(cx).is_focused(window) || self.picked.is_some() {
            return;
        }
        if key == "enter" && self.at.is_none() && !self.answered(cx) {
            cx.stop_propagation();
            self.typing = Task::ready(());
            let text = self.typed.clone();
            self.search(&text, cx);
            return cx.notify();
        }
        let hits = self.found(cx);
        let Some(last) = hits.len().checked_sub(1) else { return };
        let to = match (key, self.at) {
            ("down", None) => 0,
            ("down", Some(at)) => (at + 1).min(last),
            ("up", Some(at)) => at.saturating_sub(1),
            ("enter", at) => {
                cx.stop_propagation();
                return self.pick(&hits[at.unwrap_or(0).min(last)], window, cx);
            }
            _ => return,
        };
        cx.stop_propagation();
        self.at = Some(to);
        self.scroll.scroll_to_item(to);
        cx.notify();
    }

    fn hit(&self, at: usize, show: &Media, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let name = SharedString::from(name_of(show, self.romaji(cx)));
        let cover = [&show.cover_image.medium, &show.cover_image.large].into_iter().find(|url| !url.is_empty());
        let (over, own) = (look.hover_row, show.clone());
        let words = facts(show);
        let spoken = if words.is_empty() { name.to_string() } else { format!("{name}, {words}") };
        div()
            .id(("hit", at))
            .role(Role::ListBoxOption)
            .aria_label(SharedString::from(spoken))
            .aria_selected(self.at == Some(at))
            .flex_none()
            .h(u(HIT))
            .px(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .rounded(u(8.))
            .cursor_pointer()
            .hover(move |line| line.bg(over))
            .when(self.at == Some(at), |line| {
                line.aria_active_descendant().bg(look.hover_row).shadow(ring_inside(&look))
            })
            .on_click(cx.listener(move |page, _, window, cx| page.pick(&own, window, cx)))
            .child(
                div()
                    .flex_none()
                    .w(u(28.))
                    .h(u(40.))
                    .rounded(u(4.))
                    .overflow_hidden()
                    .bg(look.control)
                    .child(picture(cover.cloned().map(SharedString::from)).size_full()),
            )
            .child(div().flex_1().min_w_0().label_words().text_color(look.text).truncate().child(name))
            .child(div().flex_none().small_words().text_color(look.muted).child(words))
            .test_support()
            .into_any_element()
    }

    fn chosen(&self, show: &Pick, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let cover = show.cover.clone().map(|cover| {
            div()
                .flex_none()
                .w(u(32.))
                .h(u(46.))
                .rounded(u(4.))
                .overflow_hidden()
                .child(picture(Some(cover)).size_full())
        });
        div()
            .h(u(HIT))
            .flex()
            .items_center()
            .gap(u(12.))
            .children(cover)
            .child(div().flex_1().min_w_0().strong_words().text_color(look.text).truncate().child(show.name.clone()))
            .child(
                button("change-show", "Change")
                    .plain()
                    .on_click(cx.listener(|page, _, window, cx| page.change(window, cx))),
            )
            .into_any_element()
    }

    fn found_part(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = look::of(cx).clone();
        let note =
            |words: &'static str| div().h(u(NOTE)).small_words().text_color(look.muted).child(words).into_any_element();
        match self.searching(cx) {
            Search::Quiet => None,
            Search::TooShort => Some(note("Type at least 2 letters.")),
            Search::Nothing => Some(note("Nothing matched.")),
            Search::Waiting => Some(
                div()
                    .h(u(HIT))
                    .flex()
                    .items_center()
                    .gap(u(10.))
                    .child(spinner("searching", 18., look.accent_text))
                    .child(div().small_words().text_color(look.muted).child("Searching…"))
                    .into_any_element(),
            ),
            Search::Failed => Some(
                div()
                    .h(u(FIELD))
                    .flex()
                    .items_center()
                    .gap(u(12.))
                    .child(div().small_words().text_color(look.bad).child("Couldn't search."))
                    .child(button("search-again", "Try again").on_click(cx.listener(|page, _, _, cx| {
                        if let Some(hits) = &page.hits {
                            hits.again(cx);
                        }
                        cx.notify();
                    })))
                    .into_any_element(),
            ),
            Search::Found(count) => {
                let rows: Vec<_> = self.found(cx).iter().enumerate().map(|(at, show)| self.hit(at, show, cx)).collect();
                Some(
                    div()
                        .id("hits")
                        .role(Role::ListBox)
                        .aria_label("Shows found")
                        .h(u((count as f32).min(SEEN) * HIT))
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&self.scroll)
                        .children(rows)
                        .test_support()
                        .into_any_element(),
                )
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Search {
    Quiet,
    TooShort,
    Waiting,
    Failed,
    Nothing,
    Found(usize),
}

impl Focusable for Assign {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.picked.is_some() && self.one() { self.number.focus_handle(cx) } else { self.term.focus_handle(cx) }
    }
}

impl Render for Assign {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tall = self.height(cx);
        if tall != self.tall {
            self.tall = tall;
            cx.emit(Over::Taller);
        }
        let look = look::of(cx).clone();
        let saving = self.busy.is_some();
        let word = if self.busy == Some(Busy::Save) { "Saving…" } else { "Save" };
        let wanted = match (&self.picked, self.wanted) {
            (None, _) => Some("Choose the show first"),
            (Some(_), None) if self.one() => Some("Type the episode number"),
            _ => None,
        };
        let known = self.files.iter().any(|file| file.anime_id != 0);
        let top = match self.picked.clone() {
            Some(show) => self.chosen(&show, cx),
            None => div()
                .flex()
                .flex_col()
                .gap(u(GAP))
                .child(field("find-show", &self.term, "Search for the show").search())
                .children(self.found_part(cx))
                .into_any_element(),
        };
        let numbers = self.one().then(|| {
            div()
                .flex()
                .items_center()
                .gap(u(8.))
                .child(div().label_words().text_color(look.body).child("Episode"))
                .child(field("episode-number", &self.number, "Episode number").width(88.))
        });
        let line = div()
            .h(u(FIELD))
            .flex()
            .items_center()
            .gap(u(8.))
            .children(numbers)
            .child(
                button("save-match", word)
                    .main()
                    .busy(self.busy == Some(Busy::Save))
                    .off(wanted.map(SharedString::from))
                    .on_click(cx.listener(|page, _, _, cx| page.save(cx))),
            )
            .when(known, |line| {
                line.child(
                    button("not-this-show", "Not this show")
                        .plain()
                        .off(saving.then(|| "Saving…".into()))
                        .on_click(cx.listener(|page, _, _, cx| page.not_this_show(cx))),
                )
            });
        let many = (!self.one()).then(|| no_numbers(&self.files)).flatten();
        let many = many.map(|words| div().h(u(NOTE)).small_words().text_color(look.muted).child(words));
        let trouble = self.trouble.clone().map(|(_, words)| {
            div()
                .id("trouble")
                .role(Role::Alert)
                .aria_label(words.clone())
                .h(u(NOTE))
                .flex()
                .items_center()
                .gap(u(6.))
                .small_words()
                .text_color(look.bad)
                .child(icon("circle-alert").size(u(16.)).text_color(look.bad))
                .child(div().min_w_0().truncate().child(words))
        });
        let folder = self.folder_told(cx).map(|(words, old)| {
            let word = if self.busy == Some(Busy::Folder) { "Matching…" } else { "Match the whole folder" };
            let why = if saving { Some("Saving…") } else { old.then_some("Looking in the folder…") };
            div()
                .h(u(FOLDER + 1.))
                .flex()
                .items_center()
                .gap(u(12.))
                .border_t_1()
                .border_color(look.line)
                .child(
                    div()
                        .id("folder-words")
                        .flex_1()
                        .min_w_0()
                        .small_words()
                        .text_color(look.body)
                        .line_clamp(2)
                        .tooltip(crate::parts::tip(words.clone()))
                        .child(words),
                )
                .child(
                    button("match-folder", word)
                        .busy(self.busy == Some(Busy::Folder))
                        .off(why.filter(|_| self.busy != Some(Busy::Folder)).map(SharedString::from))
                        .on_click(cx.listener(|page, _, _, cx| page.save_folder(cx))),
                )
        });
        div()
            .id("assign")
            .role(Role::Group)
            .aria_label("Match to a show")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .w_full()
            .p(u(PAD))
            .flex()
            .flex_col()
            .gap(u(GAP))
            .child(top)
            .children(many)
            .child(line)
            .children(trouble)
            .children(folder)
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::browse::Names;

    #[test]
    fn a_show_is_named_as_titles_are_wanted() {
        let title = Names { romaji: "Shingeki".into(), english: "Titan".into(), ..Names::default() };
        let show = Media { id: 7, title, ..Media::default() };
        assert_eq!((name_of(&show, true).as_str(), name_of(&show, false).as_str()), ("Shingeki", "Titan"));
        let only = Names { romaji: "Shingeki".into(), ..Names::default() };
        assert_eq!(name_of(&Media { title: only, ..Media::default() }, false), "Shingeki");
        assert_eq!(name_of(&Media { id: 7, ..Media::default() }, false), "Anime 7");
    }

    #[test]
    fn the_facts_of_a_show_leave_out_what_is_not_known() {
        let show = Media { format: "TV".into(), season_year: Some(2020), episodes: Some(12), ..Media::default() };
        assert_eq!(facts(&show), "TV · 2020 · 12 eps");
        assert_eq!(facts(&Media::default()), "");
    }

    #[test]
    fn what_was_matched_is_told() {
        assert_eq!(matched_words(1, "Titan"), "Matched 1 file to Titan");
        assert_eq!(matched_words(12, "Titan"), "Matched 12 files to Titan");
    }
}
