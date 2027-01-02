use std::collections::BTreeSet;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Context, FocusHandle, Focusable, Hsla, KeyDownEvent, Role, ScrollHandle, SharedString, Window,
    div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::{exit, news};
use crate::actions;
use crate::here::alone;
use crate::images::picture;
use crate::look::{self, Look, Words, u};
use crate::nav;
use crate::pages::downloads::{now_millis, unit};
use crate::parts::controls::segments;
use crate::parts::layers::{self, At};
use crate::parts::{BAR, TARGET, docked, icon, on_phone, ring_inside};
use crate::player::panels::keys;
use crate::rules::activity::{Activity, downloads_line};
use crate::rules::downloads::{Growth, Sections, episode_rows};
use crate::rules::library::STATUSES;
use crate::rules::options::{self, Facts};
use crate::server::devices::Access;
use crate::server::library::{Counts, Shelf};
use crate::server::settings::{Account, Prefs, Profile};
use crate::server::shows::ListStatus;
use crate::server::system::{Since, Update, UpdateStage};
use crate::state::fetching::{
    AccessNow, AccountList, ActivityNow, DownloadsNow, LibraryCounts, MyProfile, PrefsOf, UpdateNow, UpdatedSince,
};
use crate::state::places::{Library, Place, Settings, Tab};
use crate::state::store::{Look as Got, Watch, watch};

const WIDE: f32 = 320.;
const ROMAJI: &str = "romaji";
const ENGLISH: &str = "english";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Account,
    All,
    Status(usize),
    Downloads,
    Goes(usize),
    Titles,
    Settings,
    Keys,
    News,
    Exit,
    State,
}

fn goes(at: usize) -> Place {
    match at {
        0 => Place::Statistics,
        1 => Place::History(Default::default()),
        _ => Place::Local(Default::default()),
    }
}

fn rows(docked: bool, settings: bool, news: bool, exits: bool) -> Vec<Vec<What>> {
    let mut rows = vec![vec![What::Account], vec![What::All]];
    rows.extend((0..3).map(|row| vec![What::Status(row * 2), What::Status(row * 2 + 1)]));
    let one = |shown: bool, what: What| shown.then(|| vec![what]);
    rows.extend(one(!docked, What::Downloads));
    rows.extend((0..3).map(|at| vec![What::Goes(at)]));
    rows.push(vec![What::Titles]);
    rows.extend(one(!docked || settings, What::Settings));
    rows.push(vec![What::Keys]);
    rows.extend(one(news, What::News));
    rows.extend(one(exits, What::Exit));
    rows.push(vec![What::State]);
    rows
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Person {
    user: Option<String>,
    title: String,
    line: String,
    lost: bool,
}

fn person(accounts: Option<&[Account]>, failed: bool, profile: Option<&Profile>) -> Person {
    let known = accounts.is_some();
    let all = accounts.unwrap_or_default();
    let signed: Vec<&Account> = all.iter().filter(|account| account.connected).collect();
    let named = profile.map(|profile| profile.shown.clone()).filter(|name| !name.is_empty());
    let user = named.or_else(|| signed.iter().map(|account| account.user.clone()).find(|user| !user.is_empty()));
    let nameless = match (known, signed.is_empty()) {
        (false, _) => "Your account",
        (_, false) => "Signed in",
        _ => "Not signed in",
    };
    let line = match (known, signed.is_empty()) {
        (false, _) if failed => "Couldn't check your accounts".into(),
        (false, _) => String::new(),
        (_, true) => "Connect AniList to sync your list".into(),
        _ => signed.iter().map(|account| account.name.as_str()).collect::<Vec<_>>().join(" · "),
    };
    let lost = all.iter().any(|account| account.reconnect);
    Person { title: user.clone().unwrap_or_else(|| nameless.into()), user, line, lost }
}

fn fresh(since: Option<&Since>, prefs: Option<&Prefs>, access: Option<&Access>) -> bool {
    let Some((since, prefs)) = since.zip(prefs) else { return false };
    options::has_unseen(since, &Facts { prefs: Some(prefs), access, ..Facts::default() })
}

fn state_words(version: &str, update: Option<&Update>) -> (String, bool) {
    let yoru = if version.is_empty() { "Yoru".to_string() } else { format!("Yoru {version}") };
    let Some(update) = update else { return (yoru, false) };
    let new = update.latest.as_ref().map(|latest| latest.version.as_str()).unwrap_or_default();
    let (words, wants) = match update.stage {
        UpdateStage::Ready => ("Restart to update".to_string(), true),
        UpdateStage::Failed => ("The update didn't download".to_string(), true),
        UpdateStage::Downloading | UpdateStage::Verifying => ("The update is downloading".to_string(), false),
        UpdateStage::Restarting => ("Restarting".to_string(), false),
        UpdateStage::Idle if update.available => (format!("{new} is out"), true),
        UpdateStage::Other => return (yoru, false),
        UpdateStage::Idle if update.fixed => return (yoru, false),
        UpdateStage::Idle if !update.check_error.is_empty() => ("Couldn't check for updates".to_string(), false),
        UpdateStage::Idle => ("Everything up to date".to_string(), false),
    };
    (format!("{yoru} · {words}"), wants)
}

fn count(counts: Option<&Counts>, status: ListStatus) -> Option<i64> {
    let word = serde_json::to_value(status).ok()?;
    counts.map(|counts| counts.statuses.get(word.as_str().unwrap_or_default()).copied().unwrap_or_default())
}

pub fn avatar(user: Option<&str>, profile: Option<&Profile>, size: f32, look: &Look) -> impl IntoElement + use<> {
    let url = profile.filter(|profile| !profile.avatar.is_empty());
    let url = url.map(|profile| SharedString::from(format!("/api/profile/avatar?v={}", profile.version)));
    let letter = user.and_then(|user| user.chars().next()).map(|first| first.to_uppercase().to_string());
    let (fill, ink) = if letter.is_some() { (look.accent, look.on_accent) } else { (look.control, look.control_text) };
    let words = letter.map(SharedString::from);
    picture(url).size(u(size)).flex_none().rounded_full().bg(fill).missing(move |_, _| {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .strong_words()
            .text_size(u(size * 0.45))
            .text_color(ink)
            .map(|all| match words {
                Some(words) => all.child(words),
                None => all.child(icon("user").size(u(size * 0.56)).text_color(ink)),
            })
    })
}

pub struct Face {
    accounts: Watch<AccountList>,
    profile: Watch<MyProfile>,
    since: Watch<UpdatedSince>,
    prefs: Watch<PrefsOf>,
    access: Watch<AccessNow>,
}

impl Face {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            accounts: watch(AccountList, cx),
            profile: watch(MyProfile, cx),
            since: watch(UpdatedSince, cx),
            prefs: watch(PrefsOf(0), cx),
            access: watch(AccessNow, cx),
        }
    }

    fn fresh(&self, cx: &App) -> bool {
        let (since, prefs, access) = (self.since.data(cx), self.prefs.data(cx), self.access.data(cx));
        on_phone() && fresh(since.as_deref(), prefs.as_deref(), access.as_deref())
    }

    pub fn spoken(&self, cx: &App) -> SharedString {
        let accounts = self.accounts.data(cx);
        let lost = person(accounts.as_deref().map(Vec::as_slice), false, None).lost;
        face_words(lost, self.fresh(cx)).into()
    }
}

fn face_words(lost: bool, new: bool) -> String {
    let parts = [
        Some("You and Yoru"),
        lost.then_some("reconnect to resume syncing"),
        new.then_some("new settings since your update"),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
}

impl Render for Face {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx);
        let (accounts, profile) = (self.accounts.data(cx), self.profile.data(cx));
        let who = person(accounts.as_deref().map(Vec::as_slice), false, profile.as_deref());
        let new = self.fresh(cx);
        let dot = if who.lost { Some(look.wait_mark) } else { new.then_some(look.accent) };
        div().relative().size(u(32.)).child(avatar(who.user.as_deref(), profile.as_deref(), 32., look)).children(
            dot.map(|ink| {
                div()
                    .absolute()
                    .top(u(-2.))
                    .right(u(-2.))
                    .size(u(12.))
                    .rounded_full()
                    .border_2()
                    .border_color(look.page)
                    .bg(ink)
            }),
        )
    }
}

pub fn menu(at: At, window: &mut Window, cx: &mut App) -> u64 {
    let view = cx.new(You::new);
    layers::panel("You and Yoru", view, at, WIDE, window, cx)
}

struct You {
    accounts: Watch<AccountList>,
    profile: Watch<MyProfile>,
    counts: Watch<LibraryCounts>,
    traffic: Watch<DownloadsNow>,
    prefs: Watch<PrefsOf>,
    since: Watch<UpdatedSince>,
    access: Watch<AccessNow>,
    update: Watch<UpdateNow>,
    activity: Option<Watch<ActivityNow>>,
    at: Option<What>,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

impl Focusable for You {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

struct Line {
    sign: &'static str,
    words: SharedString,
    note: SharedString,
    end: SharedString,
    end_ink: Option<Hsla>,
    share: Option<f32>,
}

impl Line {
    fn new(sign: &'static str, words: impl Into<SharedString>) -> Self {
        let none = SharedString::default;
        Self { sign, words: words.into(), note: none(), end: none(), end_ink: None, share: None }
    }
}

impl You {
    fn new(cx: &mut Context<Self>) -> Self {
        let access = watch(AccessNow, cx);
        let host = access.data(cx).is_some_and(|access| access.host);
        let counts = watch(LibraryCounts, cx);
        Self {
            accounts: watch(AccountList, cx),
            profile: watch(MyProfile, cx),
            counts,
            traffic: watch(DownloadsNow, cx),
            prefs: watch(PrefsOf(0), cx),
            since: watch(UpdatedSince, cx),
            access,
            update: watch(UpdateNow, cx),
            activity: host.then(|| watch(ActivityNow, cx)),
            at: None,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn host(&self, cx: &App) -> bool {
        self.access.data(cx).is_some_and(|access| access.host)
    }

    fn exits(&self, cx: &App) -> bool {
        self.host(cx) && self.prefs.data(cx).is_some_and(|prefs| prefs.word("window.on_close") == "tray")
    }

    fn order(&self, cx: &App) -> Vec<Vec<What>> {
        let news = news::any(self.update.data(cx).as_deref());
        let mut rows = rows(docked() || on_phone(), on_phone(), news, self.exits(cx) && !on_phone());
        rows.retain(|row| (!on_phone() || row != &[What::Keys]) && (!alone() || row != &[What::Goes(2)]));
        rows
    }

    fn fresh(&self, cx: &App) -> bool {
        let (since, prefs, access) = (self.since.data(cx), self.prefs.data(cx), self.access.data(cx));
        fresh(since.as_deref(), prefs.as_deref(), access.as_deref())
    }

    fn place(&self, what: What, cx: &App) -> Option<Place> {
        let settings = |tab: Option<Tab>| Place::Settings(Settings { tab, ..Settings::default() });
        Some(match what {
            What::Account => settings(Some(Tab::Accounts)),
            What::All => Place::Library(Library::default()),
            What::Status(at) => {
                let shelf = Shelf { status: STATUSES.get(at).copied(), ..Shelf::default() };
                Place::Library(Library { shelf, ..Library::default() })
            }
            What::Downloads => Place::Downloads(Default::default()),
            What::Goes(at) => goes(at),
            What::Settings => settings(self.fresh(cx).then_some(Tab::New)),
            What::State => settings(Some(Tab::About)),
            _ => return None,
        })
    }

    fn titles(&self, romaji: bool, cx: &mut App) {
        actions::pref_change(0, "display.titles", if romaji { ROMAJI } else { ENGLISH }, cx).send(cx);
    }

    fn romaji(&self, cx: &App) -> bool {
        self.prefs.data(cx).is_some_and(|prefs| prefs.word("display.titles") == ROMAJI)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let press = &event.keystroke;
        if !self.focus.is_focused(window) || press.modifiers.modified() {
            return;
        }
        let rows = self.order(cx);
        let now = self.at.and_then(|at| {
            rows.iter().enumerate().find_map(|(row, all)| Some((row, all.iter().position(|one| *one == at)?)))
        });
        let to = match (press.key.as_str(), now) {
            ("down", None) | ("home", _) => (0, 0),
            ("up", None) | ("end", _) => (rows.len() - 1, 0),
            ("down", Some((row, side))) => ((row + 1) % rows.len(), side),
            ("up", Some((row, side))) => ((row + rows.len() - 1) % rows.len(), side),
            ("left" | "right", Some(_)) if self.at == Some(What::Titles) => {
                cx.stop_propagation();
                return self.titles(press.key == "right", cx);
            }
            ("left", Some((row, _))) => (row, 0),
            ("right", Some((row, _))) => (row, 1),
            ("enter" | "space", Some(_)) => {
                cx.stop_propagation();
                if let Some(at) = self.at {
                    let view = cx.entity();
                    window.defer(cx, move |window, cx| run_held(&view, at, window, cx));
                }
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        let row = &rows[to.0];
        self.at = Some(row[to.1.min(row.len() - 1)]);
        self.scroll.scroll_to_item(to.0);
        cx.notify();
    }

    fn pressable(
        &self,
        what: What,
        id: &'static str,
        name: impl Into<SharedString>,
        look: &Look,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (over, ring) = (look.hover_row, ring_inside(look));
        let lit = self.at == Some(what) && self.focus.is_focused(window) && window.last_input_was_keyboard();
        let place = self.place(what, cx);
        let view = cx.entity();
        div()
            .id(id)
            .role(Role::MenuItem)
            .aria_label(name)
            .rounded(u(8.))
            .cursor_pointer()
            .hover(move |row| row.bg(over))
            .when(lit, |row| row.aria_active_descendant().shadow(ring).bg(over))
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                match &place {
                    Some(place) => {
                        let how = nav::how(event, cx);
                        let place = place.clone();
                        layers::close_all(window, cx);
                        nav::open_as(place, how, window, cx);
                    }
                    None => run_held(&view, what, window, cx),
                }
            })
    }

    fn account(&self, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        let got = self.accounts.look(cx);
        let failed = matches!(got, Got::Failed(_) | Got::Away);
        let profile = self.profile.data(cx);
        let who = person(got.data().map(|all| all.as_slice()), failed, profile.as_deref());
        let (line, ink) = match who.lost {
            true => ("Reconnect to resume syncing".to_string(), look.wait),
            false => (who.line.clone(), look.muted),
        };
        self.pressable(What::Account, "you-account", format!("{}, {line}. Accounts", who.title), look, window, cx)
            .min_h(u(56.))
            .px(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .child(avatar(who.user.as_deref(), profile.as_deref(), 40., look))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().strong_words().text_color(look.text).truncate().child(who.title))
                    .child(div().small_words().text_color(ink).truncate().child(line)),
            )
            .child(icon("chevron-right").size(u(16.)).text_color(look.muted))
            .test_support()
            .into_any_element()
    }

    fn all(&self, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        let total = self.counts.data(cx).map_or(0, |counts| counts.total);
        let words = if total > 0 { format!("All {total}") } else { "All".into() };
        self.pressable(What::All, "you-list", format!("My list. {words}"), look, window, cx)
            .h(u(TARGET))
            .px(u(8.))
            .flex()
            .items_center()
            .child(div().flex_1().small_words().text_color(look.muted).child("My list"))
            .child(div().label_words().text_color(look.accent_text).child(words))
            .test_support()
            .into_any_element()
    }

    fn status(&self, at: usize, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        const IDS: [&str; 6] =
            ["you-watching", "you-plan", "you-rewatching", "you-hold", "you-completed", "you-dropped"];
        let status = STATUSES[at];
        let name = Place::status_name(status);
        let count = count(self.counts.data(cx).as_deref(), status);
        let spoken = count.map_or_else(|| name.to_string(), |count| format!("{name}, {count}"));
        let ink = if count == Some(0) { look.quiet } else { look.body };
        self.pressable(What::Status(at), IDS[at], spoken, look, window, cx)
            .flex_1()
            .min_w_0()
            .h(u(TARGET))
            .px(u(12.))
            .flex()
            .items_center()
            .justify_between()
            .gap(u(8.))
            .bg(look.control.opacity(0.5))
            .child(div().min_w_0().truncate().label_words().text_color(look.text).child(name))
            .children(count.map(|count| div().small_words().text_color(ink).child(count.to_string())))
            .test_support()
            .into_any_element()
    }

    fn line(
        &self,
        what: What,
        id: &'static str,
        line: Line,
        look: &Look,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let spoken = [&line.words, &line.note, &line.end].into_iter().filter(|part| !part.is_empty());
        let spoken = spoken.map(SharedString::as_ref).collect::<Vec<_>>().join(", ");
        self.pressable(what, id, spoken, look, window, cx)
            .min_h(u(TARGET))
            .px(u(8.))
            .py(u(4.))
            .flex()
            .items_center()
            .gap(u(12.))
            .child(icon(line.sign).size(u(18.)).text_color(look.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().label_words().text_color(look.text).child(line.words))
                    .when(!line.note.is_empty(), |all| {
                        all.child(div().small_words().text_color(look.muted).truncate().child(line.note))
                    }),
            )
            .children(line.share.map(|share| {
                div()
                    .w(u(48.))
                    .h(u(4.))
                    .rounded_full()
                    .bg(look.edge)
                    .child(div().h_full().rounded_full().bg(look.accent).w(relative(share.clamp(0.02, 1.))))
            }))
            .when(!line.end.is_empty(), |row| {
                row.child(div().small_words().text_color(line.end_ink.unwrap_or(look.muted)).child(line.end))
            })
            .test_support()
            .into_any_element()
    }

    fn downloads(&self, cx: &App) -> Line {
        let mut line = Line::new("download", "Downloads");
        let Some(traffic) = self.traffic.data(cx) else { return line };
        let rows = episode_rows(&traffic.downloads.items, &mut Growth::default(), now_millis());
        let sections = Sections::sort(rows, &traffic.queue.items, &BTreeSet::new());
        let activity = Activity::of_downloads(&sections);
        if !activity.idle(false) {
            let unit = unit(self.prefs.data(cx).as_deref());
            line.note = downloads_line(&sections, unit, traffic.queue.paused, false).into();
            line.share = activity.ring().filter(|ring| !ring.spins).map(|ring| ring.share as f32);
        }
        line
    }

    fn title_row(&self, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        let view = cx.entity();
        let lit = self.at == Some(What::Titles) && self.focus.is_focused(window) && window.last_input_was_keyboard();
        let ring = ring_inside(look);
        let now = if self.romaji(cx) { "Romaji" } else { "English" };
        div()
            .id("you-titles-row")
            .role(Role::MenuItem)
            .aria_label(format!("Show names in, {now}"))
            .px(u(8.))
            .py(u(4.))
            .rounded(u(8.))
            .when(lit, |row| row.aria_active_descendant().shadow(ring))
            .flex()
            .items_center()
            .gap(u(8.))
            .child(div().flex_1().label_words().text_color(look.text).child("Show names in"))
            .child(
                segments("you-titles", "Show names in", self.romaji(cx))
                    .part(false, "English")
                    .part(true, "Romaji")
                    .on_change(move |romaji, _, cx| view.update(cx, |you, cx| you.titles(romaji, cx))),
            )
            .into_any_element()
    }

    fn draw(&self, what: What, look: &Look, window: &Window, cx: &Context<Self>) -> AnyElement {
        const IDS: [&str; 3] = ["you-statistics", "you-history", "you-local"];
        match what {
            What::Account => self.account(look, window, cx),
            What::All => self.all(look, window, cx),
            What::Status(at) => self.status(at, look, window, cx),
            What::Titles => self.title_row(look, window, cx),
            What::Downloads => self.line(what, "you-downloads", self.downloads(cx), look, window, cx),
            What::Goes(at) => {
                let place = goes(at);
                self.line(what, IDS[at], Line::new(place.icon(), place.title()), look, window, cx)
            }
            What::Settings => {
                let mut line = Line::new("settings", "Settings");
                if self.fresh(cx) {
                    (line.end, line.end_ink) = ("New".into(), Some(look.accent_text));
                }
                self.line(what, "you-settings", line, look, window, cx)
            }
            What::Keys => {
                let line = Line { end: "?".into(), ..Line::new("keyboard", "Keyboard shortcuts") };
                self.line(what, "you-keys", line, look, window, cx)
            }
            What::News => self.line(what, "you-news", Line::new("sparkles", "What's new"), look, window, cx),
            What::Exit => {
                let (traffic, activity) = (self.traffic.data(cx), self.activity.as_ref().and_then(|now| now.data(cx)));
                let summary = exit::Stops::of(traffic.as_deref(), activity.as_deref()).summary();
                let line = Line { note: summary.into(), ..Line::new("power", "Exit Yoru") };
                self.line(what, "you-exit", line, look, window, cx)
            }
            What::State => {
                let update = self.update.data(cx);
                let version = update.as_ref().map(|update| update.current.clone()).filter(|now| !now.is_empty());
                let version = version.or_else(|| self.since.data(cx).map(|since| since.current.clone()));
                let own = update.as_deref().filter(|_| self.host(cx));
                let (words, wants) = state_words(&version.unwrap_or_default(), own);
                self.pressable(what, "you-state", words.clone(), look, window, cx)
                    .min_h(u(TARGET))
                    .px(u(8.))
                    .flex()
                    .items_center()
                    .small_words()
                    .text_color(if wants { look.accent_text } else { look.muted })
                    .child(words)
                    .test_support()
                    .into_any_element()
            }
        }
    }
}

fn run_held(view: &gpui::Entity<You>, what: What, window: &mut Window, cx: &mut App) {
    if let Some(place) = view.read(cx).place(what, cx) {
        layers::close_all(window, cx);
        nav::open(place, window, cx);
        return;
    }
    match what {
        What::Titles => view.update(cx, |you, cx| you.titles(!you.romaji(cx), cx)),
        What::Keys => {
            layers::close_all(window, cx);
            keys::open(window, cx);
        }
        What::News if news::any(view.read(cx).update.data(cx).as_deref()) => {
            layers::close_all(window, cx);
            news::open(window, cx);
        }
        What::Exit => {
            layers::close_all(window, cx);
            exit::ask(window, cx);
        }
        _ => {}
    }
}

impl Render for You {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        if self.activity.is_none() && self.host(cx) {
            self.activity = Some(watch(ActivityNow, cx));
        }
        let one = window.rem_size() / 16.;
        let most = (window.viewport_size().height / one - BAR - 24.).max(200.);
        let places = if docked() || on_phone() { What::Goes(0) } else { What::Downloads };
        let ruled = [What::All, places, What::Titles];
        let ends = if self.exits(cx) { What::Exit } else { What::State };
        let rows: Vec<_> = self
            .order(cx)
            .into_iter()
            .map(|row| {
                let over = ruled.contains(&row[0]) || row[0] == ends;
                let status = matches!(row[0], What::Status(_));
                div()
                    .when(over, |all| all.mt(u(4.)).pt(u(4.)).border_t_1().border_color(look.line))
                    .when(status, |all| all.flex().gap(u(4.)).pb(u(4.)))
                    .children(row.into_iter().map(|what| self.draw(what, &look, window, cx)))
            })
            .collect();
        div()
            .id("you")
            .role(Role::Menu)
            .aria_label("You and Yoru")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .max_h(u(most))
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .p(u(8.))
            .children(rows)
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::system::Latest;

    fn account(name: &str, user: &str) -> Account {
        Account { name: name.into(), user: user.into(), connected: true, ..Account::default() }
    }

    #[test]
    fn what_the_bottom_bar_shows_is_not_in_the_menu_too() {
        let has = |rows: Vec<Vec<What>>, what: What| rows.iter().flatten().any(|row| *row == what);
        assert!(!has(rows(true, false, false, false), What::Downloads));
        assert!(!has(rows(true, false, false, false), What::Settings));
        assert!(has(rows(true, true, false, false), What::Settings));
        assert!(has(rows(false, false, false, false), What::Downloads));
        assert!(has(rows(false, false, false, false), What::Settings));
        assert!(!has(rows(true, true, false, true), What::News) && has(rows(true, true, true, true), What::News));
        assert_eq!(rows(true, false, false, true).last(), Some(&vec![What::State]));
    }

    #[test]
    fn the_account_line_says_where_the_list_goes() {
        let two = [account("AniList", ""), account("MyAnimeList", "tons")];
        let who = person(Some(&two), false, None);
        assert_eq!((who.title.as_str(), who.line.as_str()), ("tons", "AniList · MyAnimeList"));
        let named = Profile { shown: "Tons".into(), ..Profile::default() };
        assert_eq!(person(Some(&two), false, Some(&named)).title, "Tons");
        assert_eq!(person(Some(&two[..1]), false, None).title, "Signed in");
        let none = person(Some(&[]), false, None);
        assert_eq!((none.title.as_str(), none.line.as_str()), ("Not signed in", "Connect AniList to sync your list"));
        let away = person(None, true, None);
        assert_eq!((away.title.as_str(), away.line.as_str()), ("Your account", "Couldn't check your accounts"));
    }

    #[test]
    fn the_button_says_what_its_dot_means() {
        assert_eq!(face_words(false, false), "You and Yoru");
        assert_eq!(face_words(true, true), "You and Yoru, reconnect to resume syncing, new settings since your update");
    }

    #[test]
    fn a_lost_account_is_named() {
        let lost = [Account { reconnect: true, ..account("AniList", "a") }];
        assert!(person(Some(&lost), false, None).lost);
    }

    #[test]
    fn the_last_line_tells_the_state() {
        let update = Update { stage: UpdateStage::Idle, ..Update::default() };
        assert_eq!(state_words("2", Some(&update)), ("Yoru 2 · Everything up to date".into(), false));
        assert_eq!(state_words("2", None), ("Yoru 2".into(), false));
        let latest = Some(Latest { version: "3".into(), ..Latest::default() });
        let out = Update { available: true, latest, ..update };
        assert_eq!(state_words("2", Some(&out)), ("Yoru 2 · 3 is out".into(), true));
        let ready = Update { stage: UpdateStage::Ready, ..out };
        assert_eq!(state_words("2", Some(&ready)), ("Yoru 2 · Restart to update".into(), true));
    }

    #[test]
    fn counts_come_by_status() {
        let mut counts = Counts::default();
        counts.statuses.insert("CURRENT".into(), 12);
        assert_eq!(count(Some(&counts), ListStatus::Current), Some(12));
        assert_eq!(count(Some(&counts), ListStatus::Dropped), Some(0));
        assert_eq!(count(None, ListStatus::Current), None);
    }
}
