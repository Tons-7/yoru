use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, AsyncApp, Context, Div, Entity, FocusHandle, Focusable, Role, SharedString, Subscription, Task,
    WeakEntity, Window, div,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::bits::{count, input, small, stack, told, typed};
use crate::look::{self, Words, u};
use crate::parts::button::{Button, button};
use crate::parts::card::Tone;
use crate::parts::controls::{field, segments};
use crate::parts::{icon, layers, on_phone, ring_inside};
use crate::server::carry::{Applied, CarriedPart, Carry, CarryStage, Part, Way};
use crate::server::live::Stale;
use crate::server::{Client, Fault, Reply};
use crate::state::store::{self, Change};
use crate::state::{pc, undo};
use crate::system::shell::{self, Near};

pub const ROW: &str = "copy-setup";
const TITLE: &str = "Copy setup";
const WIDE: f32 = 480.;
const LOOK: Duration = Duration::from_secs(1);
const LISTEN: Duration = Duration::from_millis(300);
const MOST_MISSES: usize = 15;
const LONGEST_COMING: usize = 60;
const HELD_NO_MORE: u16 = 409;

const TAKES: &str =
    concat!("Gets the other device's release sites, AniList, settings and list for ", here!(), ". You pick which.");
const GIVES: &str =
    concat!("Sends the release sites, AniList, settings and list of ", here!(), ". You pick on the other device.");
const WHERE: &str = "On that PC: Settings, Phones and TVs, beside the QR code. Allow other devices has to be on.";
const SCAN: &str = "Easier: scan the QR code there with this device's camera, then pick Copy its setup.";
const FROM_A_PHONE: &str = "Is the other device a phone? Start this on the phone instead.";
const MAL: &str = "MyAnimeList is never copied. Sign in to it on each device.";
const COMING: &str = "Waiting for the other device to send its setup…";
const NOT_NEAR: &str = "Yoru needs permission to reach devices on your Wi-Fi. Allow it, then try again.";
const NOT_ANSWERING: &str = "Yoru isn't answering here. Try again.";
const NOTHING_CAME: &str = "Nothing arrived. Start again on the other device.";
const STOPPED: &str = "That copy stopped. Start again.";
const NOTHING_THERE: &str = "There's nothing to copy there yet.";
const ALL_SAME: &str = "All of it is already the same here.";

static OPEN: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq)]
enum Stage {
    Typing,
    Asking,
    Code(SharedString),
    Coming,
    Choosing,
    Copying,
    Copied,
    Sent,
    Over,
}

#[derive(Debug, PartialEq)]
enum Heard {
    Goes(Stage),
    Arrived,
    Sent,
    Stops(SharedString),
}

pub struct Copying {
    way: Way,
    base: Option<String>,
    receives: bool,
    address: Entity<InputState>,
    stage: Stage,
    failed: SharedString,
    from: String,
    parts: Vec<CarriedPart>,
    ticked: BTreeSet<Part>,
    done: BTreeSet<Part>,
    faults: BTreeMap<Part, String>,
    misses: usize,
    waited: usize,
    live: Rc<Cell<bool>>,
    finished: Rc<Cell<bool>>,
    safe: FocusHandle,
    work: Option<Task<()>>,
    _ear: Subscription,
}

fn title(part: Part) -> &'static str {
    match part {
        Part::Sites => "Release sites",
        Part::AniList => "AniList",
        Part::Profile => "Name and picture",
        Part::Jimaku => "Jimaku key",
        Part::Choices => "Settings",
        Part::List => "List and progress",
        Part::Other => "",
    }
}

fn also_to(words: &str, goes: &str) -> String {
    if goes.is_empty() { words.into() } else { format!("{words} Also goes to {goes}.") }
}

fn about(part: &CarriedPart, anilist: bool) -> String {
    if part.same {
        return "Already the same here".into();
    }
    let (name, old) = (part.name.as_str(), part.replaces.as_str());
    let (first, then) = match part.id {
        Part::Sites => (format!("{}.", count(part.count, "new site", "new sites")), "The ones here stay.".into()),
        Part::AniList => {
            let first = if name.is_empty() { "The sign-in.".into() } else { format!("Signs in as {name}.") };
            (first, if old.is_empty() { String::new() } else { format!("Replaces {old} here.") })
        }
        Part::Profile => {
            let first = if name.is_empty() { "The picture.".into() } else { format!("{name}.") };
            let then = match old {
                "" => String::new(),
                "your picture" => "Replaces your picture here.".into(),
                old => format!("Replaces {old} here."),
            };
            (first, then)
        }
        Part::Jimaku => {
            let then = if old.is_empty() { "" } else { "Replaces the key here." };
            ("For Japanese subtitles.".into(), then.into())
        }
        Part::Choices => {
            let then = match old.parse::<i64>().unwrap_or_default() {
                0 => String::new(),
                1 => "Replaces 1 you changed here.".into(),
                many => format!("Replaces {many} you changed here."),
            };
            (format!("{}.", count(part.count, "setting changes", "settings change")), then)
        }
        Part::List if part.account && anilist => {
            let tick = "Tick for your notes and shows only MyAnimeList has.";
            ("Most comes with AniList.".into(), also_to(tick, &part.goes_mal))
        }
        Part::List => {
            let joins = "Joins the list here. Progress never goes back.";
            (format!("{}.", count(part.count, "show", "shows")), also_to(joins, &part.goes))
        }
        Part::Other => return String::new(),
    };
    if then.is_empty() { first } else { format!("{first} {then}") }
}

fn usual_ticks(parts: &[CarriedPart]) -> BTreeSet<Part> {
    parts.iter().filter(|part| part.on && !part.same).map(|part| part.id).collect()
}

fn to_copy(parts: &[CarriedPart], ticked: &BTreeSet<Part>, done: &BTreeSet<Part>) -> Vec<Part> {
    let open = |part: &&CarriedPart| !part.same && ticked.contains(&part.id) && !done.contains(&part.id);
    parts.iter().filter(open).map(|part| part.id).collect()
}

fn signs_in(parts: &[CarriedPart], ticked: &BTreeSet<Part>, done: &BTreeSet<Part>) -> bool {
    let chosen = ticked.contains(&Part::AniList) || done.contains(&Part::AniList);
    chosen || parts.iter().any(|part| part.id == Part::AniList && part.same)
}

fn named(done: &BTreeSet<Part>) -> String {
    let names: Vec<&str> = done.iter().map(|part| title(*part)).collect();
    if names.is_empty() { String::new() } else { format!("{}.", names.join(", ")) }
}

fn heard(carry: &Carry, waited: &mut usize) -> Heard {
    match carry.stage {
        CarryStage::Asking => Heard::Goes(Stage::Asking),
        CarryStage::Waiting => Heard::Goes(Stage::Code(carry.code.clone().into())),
        CarryStage::Coming => {
            *waited += 1;
            if *waited > LONGEST_COMING { Heard::Stops(NOTHING_CAME.into()) } else { Heard::Goes(Stage::Coming) }
        }
        CarryStage::Ready => Heard::Arrived,
        CarryStage::Sent => Heard::Sent,
        CarryStage::Failed if !carry.problem.is_empty() => Heard::Stops(carry.problem.clone().into()),
        CarryStage::Failed | CarryStage::Other => Heard::Stops(STOPPED.into()),
    }
}

fn the(device: &str) -> String {
    if device.is_empty() { "the other device".into() } else { format!("the {device}") }
}

pub fn device(name: &str) -> String {
    match name.strip_prefix("Yoru app").map(|rest| rest.trim_start_matches(" on ")) {
        Some("Android") => "the Android device".into(),
        Some("Mac") => "the Mac".into(),
        Some(system @ ("Windows" | "Linux")) => format!("the {system} PC"),
        Some(_) => "the other device".into(),
        None => name.into(),
    }
}

pub fn open(window: &mut Window, cx: &mut App) {
    show(None, false, window, cx);
}

pub fn open_to(base: String, window: &mut Window, cx: &mut App) {
    show(Some(base), false, window, cx);
}

pub fn receive(window: &mut Window, cx: &mut App) {
    show(None, true, window, cx);
}

fn show(base: Option<String>, receives: bool, window: &mut Window, cx: &mut App) {
    layers::close_one(OPEN.load(Ordering::Relaxed), window, cx);
    let view = cx.new(|cx| Copying::new(base, receives, window, cx));
    let (live, finished) = (view.read(cx).live.clone(), view.read(cx).finished.clone());
    let id = layers::dialog(TITLE, view, WIDE, window, cx);
    OPEN.store(id, Ordering::Relaxed);
    let closed = move |window: &mut Window, cx: &mut App| {
        let_go(&live, cx);
        if finished.replace(false) {
            crate::pages::setup::after_copy(window, cx);
        }
    };
    layers::when_closed(id, closed, window, cx);
}

fn let_go(live: &Cell<bool>, cx: &mut App) {
    if live.replace(false) {
        Change::new(|yoru| yoru.end_carry()).otherwise(|_, _| {}).send(cx);
    }
}

fn close(window: &mut Window, cx: &mut App) {
    layers::close_one(OPEN.load(Ordering::Relaxed), window, cx);
}

pub fn control(off: Option<SharedString>) -> Button {
    button("copy-setup-open", "Start").name("Copy setup between devices").off(off).on_click(|_, window, cx| {
        open(window, cx);
    })
}

impl Focusable for Copying {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let types = self.stage == Stage::Typing && self.base.is_none() && !on_phone();
        if types { self.address.focus_handle(cx) } else { self.safe.clone() }
    }
}

impl Copying {
    fn new(base: Option<String>, receives: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = input("192.168.1.20", "", window, cx);
        let ear = cx.subscribe(&address, |copying: &mut Self, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { .. } => copying.begin(cx),
            InputEvent::Change => {
                copying.failed = SharedString::default();
                cx.notify();
            }
            _ => {}
        });
        let mut copying = Self {
            way: Way::Take,
            base,
            receives,
            address,
            stage: if receives { Stage::Coming } else { Stage::Typing },
            failed: SharedString::default(),
            from: String::new(),
            parts: Vec::new(),
            ticked: BTreeSet::new(),
            done: BTreeSet::new(),
            faults: BTreeMap::new(),
            misses: 0,
            waited: 0,
            live: Rc::new(Cell::new(receives)),
            finished: Rc::default(),
            safe: cx.focus_handle(),
            work: None,
            _ear: ear,
        };
        if receives {
            let yoru = store::here(cx).read(cx).yoru().clone();
            copying.work = Some(cx.spawn(async move |view, cx| Self::follow(yoru, &view, cx).await));
        }
        copying
    }

    fn fail(&mut self, words: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.stage = if self.receives { Stage::Over } else { Stage::Typing };
        self.failed = words.into();
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.work = None;
        let_go(&self.live, cx);
        self.fail("", cx);
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        if self.stage != Stage::Typing {
            return;
        }
        let base = match &self.base {
            Some(base) => base.clone(),
            None => match pc::address(&typed(&self.address, cx)) {
                Ok(base) => base,
                Err(wrong) => return self.fail(wrong.words(), cx),
            },
        };
        (self.stage, self.failed) = (Stage::Asking, SharedString::default());
        (self.misses, self.waited) = (0, 0);
        let (yoru, way) = (store::here(cx).read(cx).yoru().clone(), self.way);
        self.work = Some(cx.spawn(async move |view, cx| {
            loop {
                match shell::near() {
                    Near::Yes => break,
                    Near::No => {
                        let _ = view.update(cx, |copying, cx| copying.fail(NOT_NEAR, cx));
                        return;
                    }
                    Near::Asking => cx.background_executor().timer(LISTEN).await,
                }
            }
            let _ = view.update(cx, |copying, _| copying.live.set(true));
            let asking = yoru.clone();
            let got = cx.background_spawn(async move { asking.begin_carry(&base, way) }).await;
            let goes_on = view.update(cx, |copying, cx| match got {
                Ok(carry) => copying.take(&carry, cx),
                Err(fault) => {
                    let_go(&copying.live, cx);
                    copying.fail(fault.words, cx);
                    false
                }
            });
            if goes_on.unwrap_or(false) {
                Self::follow(yoru, &view, cx).await;
            }
        }));
        cx.notify();
    }

    async fn follow(yoru: Client, view: &WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(LOOK).await;
            let asking = yoru.clone();
            let got = cx.background_spawn(async move { asking.carry() }).await;
            if !view.update(cx, |copying, cx| copying.hear(got, cx)).unwrap_or(false) {
                return;
            }
        }
    }

    fn hear(&mut self, got: Reply<Carry>, cx: &mut Context<Self>) -> bool {
        let Ok(carry) = got else {
            self.misses += 1;
            if self.misses < MOST_MISSES {
                return true;
            }
            let_go(&self.live, cx);
            self.fail(NOT_ANSWERING, cx);
            return false;
        };
        self.misses = 0;
        self.take(&carry, cx)
    }

    fn take(&mut self, carry: &Carry, cx: &mut Context<Self>) -> bool {
        if !carry.from.is_empty() {
            self.from = carry.from.clone();
        }
        match heard(carry, &mut self.waited) {
            Heard::Goes(stage) => {
                if self.stage != stage {
                    self.stage = stage;
                    cx.notify();
                }
                return true;
            }
            Heard::Arrived => {
                self.parts = carry.parts.iter().filter(|part| part.id != Part::Other).cloned().collect();
                self.ticked = usual_ticks(&self.parts);
                self.done.clear();
                self.faults.clear();
                self.stage = Stage::Choosing;
                cx.notify();
            }
            Heard::Sent => {
                let_go(&self.live, cx);
                self.stage = Stage::Sent;
                cx.notify();
            }
            Heard::Stops(words) => {
                let_go(&self.live, cx);
                self.fail(words, cx);
            }
        }
        false
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let parts = to_copy(&self.parts, &self.ticked, &self.done);
        if parts.is_empty() || self.stage != Stage::Choosing {
            return;
        }
        (self.stage, self.failed) = (Stage::Copying, SharedString::default());
        self.faults.clear();
        let (view, wrong, asked) = (cx.weak_entity(), cx.weak_entity(), parts.clone());
        Change::new(move |yoru| yoru.apply_carry(&parts))
            .makes_old(Stale::everything())
            .then(move |got: &Applied, cx| {
                if view.update(cx, |copying, cx| copying.applied(&asked, got, cx)).is_err() {
                    after_closing(got, cx);
                }
            })
            .otherwise(move |fault, cx| {
                if wrong.update(cx, |copying, cx| copying.refused(fault, cx)).is_err() {
                    undo::warn(format!("The setup didn't copy. {}", fault.words), None, cx);
                }
            })
            .send(cx);
        cx.notify();
    }

    fn applied(&mut self, asked: &[Part], got: &Applied, cx: &mut Context<Self>) {
        self.faults = got.failed.clone();
        self.done.extend(asked.iter().filter(|part| !got.failed.contains_key(part)));
        self.finished.set(!self.done.is_empty());
        if got.failed.is_empty() {
            self.live.set(false);
            self.stage = Stage::Copied;
        } else {
            self.stage = Stage::Choosing;
        }
        cx.notify();
    }

    fn refused(&mut self, fault: &Fault, cx: &mut Context<Self>) {
        if fault.status == HELD_NO_MORE {
            self.live.set(false);
            return self.fail(fault.words.clone(), cx);
        }
        (self.stage, self.failed) = (Stage::Choosing, fault.words.clone().into());
        cx.notify();
    }

    fn turn(&mut self, part: Part, cx: &mut Context<Self>) {
        if !self.ticked.remove(&part) {
            self.ticked.insert(part);
        }
        self.faults.remove(&part);
        cx.notify();
    }

    fn trouble(&self, cx: &App) -> Option<AnyElement> {
        (!self.failed.is_empty()).then(|| told("carry-failed", Tone::Bad, self.failed.clone(), cx))
    }

    fn typing(&self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let words = if self.way == Way::Give { GIVES } else { TAKES };
        let ways = segments("carry-way", "Which way", self.way)
            .part(Way::Take, concat!("To ", here!()))
            .part(Way::Give, concat!("From ", here!()))
            .wide()
            .off(busy.then(SharedString::default))
            .on_change(move |way, _, cx| {
                view.update(cx, |copying, cx| {
                    (copying.way, copying.failed) = (way, SharedString::default());
                    cx.notify();
                });
            });
        let place = match &self.base {
            Some(base) => {
                let name = base.trim_start_matches("http://").to_string();
                tile("carry-pc", format!("The PC at {name}"), name, cx).strong_words().into_any_element()
            }
            None => field("carry-address", &self.address, "The other device's address")
                .labelled()
                .help(WHERE)
                .error(self.failed.clone())
                .off(busy.then(SharedString::default))
                .tall()
                .into_any_element(),
        };
        let scanned = self.base.is_some();
        stack()
            .gap(u(16.))
            .child(ways)
            .child(small(words, cx))
            .child(place)
            .when(!scanned && !on_phone(), |all| all.child(small(FROM_A_PHONE, cx)))
            .when(!scanned && on_phone() && self.way == Way::Take, |all| all.child(small(SCAN, cx)))
            .children(if scanned { self.trouble(cx) } else { None })
            .when(self.failed == NOT_NEAR, |all| all.child(div().flex().child(super::pc::android_settings())))
            .child(
                foot()
                    .when(busy, |all| {
                        all.child(
                            button("carry-stop", "Cancel").on_click(cx.listener(|copying, _, _, cx| copying.stop(cx))),
                        )
                    })
                    .child(
                        button("carry-begin", if busy { "Asking…" } else { "Continue" })
                            .main()
                            .focus(&self.safe)
                            .busy(busy)
                            .on_click(cx.listener(|copying, _, _, cx| copying.begin(cx))),
                    ),
            )
            .into_any_element()
    }

    fn code(&self, code: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let there = the(&self.from);
        let words = format!("On {there} itself, open Yoru's Settings, then Phones and TVs. Under Pair a device, type:");
        stack()
            .gap(u(16.))
            .child(small(words, cx))
            .child(tile("carry-code", format!("The code is {code}"), code.clone(), cx).title_words())
            .child(self.waits(format!("Waiting for {there}…"), cx))
            .into_any_element()
    }

    fn waits(&self, words: impl Into<SharedString>, cx: &mut Context<Self>) -> Div {
        let receives = self.receives;
        let stop = cx.listener(move |copying: &mut Self, _: &gpui::ClickEvent, window, cx| {
            if receives {
                return window.defer(cx, close);
            }
            copying.stop(cx);
        });
        foot()
            .justify_between()
            .items_center()
            .child(small(words, cx).flex_1().min_w(u(140.)))
            .child(button("carry-stop", "Cancel").focus(&self.safe).on_click(stop))
    }

    fn part(&self, at: usize, part: &CarriedPart, last: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look::of(cx).clone();
        let id = part.id;
        let copied = self.done.contains(&id);
        let settled = copied || part.same;
        let still = settled || self.stage == Stage::Copying;
        let on = copied || self.ticked.contains(&id);
        let words =
            if copied { "Copied".to_string() } else { about(part, signs_in(&self.parts, &self.ticked, &self.done)) };
        let fault = self.faults.get(&id).cloned();
        let (ring, over) = (ring_inside(&look), look.hover_row);
        let sign = if settled {
            let ink = if copied { look.good } else { look.muted };
            div().size(u(24.)).flex().items_center().justify_center().child(icon("check").size(u(18.)).text_color(ink))
        } else {
            div()
                .size(u(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(u(6.))
                .border_2()
                .border_color(if on { look.accent } else { look.muted })
                .when(on, |tick| tick.bg(look.accent).child(icon("check").size(u(16.)).text_color(look.on_accent)))
        };
        div()
            .id(("carry-part", at))
            .role(Role::CheckBox)
            .aria_label(title(id))
            .aria_description(words.clone())
            .aria_toggled(on.into())
            .w_full()
            .min_h(u(56.))
            .px(u(12.))
            .py(u(8.))
            .flex()
            .items_center()
            .gap(u(12.))
            .when(at == 0, |all| all.rounded_t(u(12.)))
            .when(last, |all| all.rounded_b(u(12.)))
            .when(at > 0, |all| all.border_t_1().border_color(look.line))
            .when(still, |all| all.aria_disabled(true))
            .when(!still, |all| {
                all.tab_index(0)
                    .cursor_pointer()
                    .hover(move |all| all.bg(over))
                    .focus_visible(move |all| all.shadow(ring))
                    .on_click(cx.listener(move |copying, _, _, cx| copying.turn(id, cx)))
            })
            .child(div().flex_none().child(sign))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div().label_words().text_color(if part.same { look.muted } else { look.text }).child(title(id)),
                    )
                    .child(small(words, cx))
                    .children(fault.map(|fault| {
                        div()
                            .id("fault")
                            .role(Role::Alert)
                            .aria_label(fault.clone())
                            .small_words()
                            .text_color(look.bad)
                            .child(fault)
                            .test_support()
                    })),
            )
            .test_support()
    }

    fn choosing(&self, cx: &mut Context<Self>) -> AnyElement {
        let look = look::of(cx).clone();
        let busy = self.stage == Stage::Copying;
        let last = self.parts.len().saturating_sub(1);
        let open = self.parts.iter().any(|part| !part.same && !self.done.contains(&part.id));
        let ready = !to_copy(&self.parts, &self.ticked, &self.done).is_empty();
        let words = match (self.parts.is_empty(), open) {
            (true, _) => NOTHING_THERE.to_string(),
            (_, false) => ALL_SAME.to_string(),
            _ => format!(concat!("From {}. Tick what to copy to ", here!(), "."), the(&self.from)),
        };
        let rows: Vec<_> =
            self.parts.iter().enumerate().map(|(at, part)| self.part(at, part, at == last, cx)).collect();
        let leave = if self.done.is_empty() && open { "Cancel" } else { "Done" };
        let copy = if self.faults.is_empty() { "Copy" } else { "Try again" };
        let leave = button("carry-leave", leave).on_click(|_, window, cx| close(window, cx));
        let leave = if open { leave } else { leave.main().focus(&self.safe) };
        stack()
            .gap(u(16.))
            .child(small(words, cx))
            .when(!rows.is_empty(), |all| {
                all.child(div().w_full().flex().flex_col().rounded(u(12.)).bg(look.card).children(rows))
            })
            .child(small(MAL, cx))
            .children(self.trouble(cx))
            .child(foot().child(leave).when(open, |all| {
                all.child(
                    button("carry-copy", if busy { "Copying…" } else { copy })
                        .main()
                        .focus(&self.safe)
                        .busy(busy)
                        .off((!ready && !busy).then(|| SharedString::from("Tick something first")))
                        .on_click(cx.listener(|copying, _, _, cx| copying.copy(cx))),
                )
            }))
            .into_any_element()
    }

    fn ended(&self, tone: Tone, words: impl Into<SharedString>, more: Vec<String>, cx: &App) -> AnyElement {
        let more = more.into_iter().filter(|words| !words.is_empty());
        stack()
            .gap(u(16.))
            .child(told("carry-ended", tone, words, cx))
            .children(more.map(|words| small(words, cx)).collect::<Vec<_>>())
            .child(
                foot().child(
                    button("carry-done", if tone == Tone::Bad { "Close" } else { "Done" })
                        .main()
                        .focus(&self.safe)
                        .on_click(|_, window, cx| close(window, cx)),
                ),
            )
            .into_any_element()
    }
}

fn after_closing(got: &Applied, cx: &mut App) {
    if got.failed.is_empty() {
        undo::say("Setup copied", cx);
        return;
    }
    let names = named(&got.failed.keys().copied().collect());
    undo::warn(format!("Not copied: {names}"), None, cx);
}

fn foot() -> Div {
    div().w_full().flex().flex_wrap().justify_end().gap(u(8.))
}

fn tile(id: &'static str, spoken: String, words: impl Into<SharedString>, cx: &App) -> gpui::Stateful<Div> {
    let look = look::of(cx);
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(spoken)
        .w_full()
        .py(u(16.))
        .px(u(12.))
        .rounded(u(12.))
        .bg(look.tint)
        .text_color(look.on_tint)
        .flex()
        .justify_center()
        .child(words.into())
}

impl Render for Copying {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.stage {
            Stage::Typing => self.typing(false, cx),
            Stage::Asking => self.typing(true, cx),
            Stage::Code(code) => {
                let code = code.clone();
                self.code(&code, cx)
            }
            Stage::Coming => stack().child(self.waits(COMING, cx)).into_any_element(),
            Stage::Choosing | Stage::Copying => self.choosing(cx),
            Stage::Copied => {
                let signed = self.done.contains(&Part::AniList);
                let list = if signed { "Your list arrives from AniList in a moment." } else { "" };
                let more = vec![named(&self.done), list.into(), MAL.into()];
                self.ended(Tone::Good, concat!("Copied to ", here!(), "."), more, cx)
            }
            Stage::Sent => {
                let more = format!("Pick what to copy on {}.", the(&self.from));
                self.ended(Tone::Good, "Sent.", vec![more], cx)
            }
            Stage::Over => self.ended(Tone::Bad, self.failed.clone(), Vec::new(), cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(id: Part) -> CarriedPart {
        CarriedPart { id, on: true, ..CarriedPart::default() }
    }

    fn at(stage: CarryStage) -> Carry {
        Carry { stage, ..Carry::default() }
    }

    #[test]
    fn every_part_says_what_it_does_here() {
        let words = |part: CarriedPart| about(&part, false);
        assert_eq!(words(CarriedPart { count: 1, ..part(Part::Sites) }), "1 new site. The ones here stay.");
        assert_eq!(words(CarriedPart { count: 3, ..part(Part::Sites) }), "3 new sites. The ones here stay.");
        let account = CarriedPart { name: "mika".into(), ..part(Part::AniList) };
        assert_eq!(words(account.clone()), "Signs in as mika.");
        assert_eq!(words(CarriedPart { replaces: "rin".into(), ..account }), "Signs in as mika. Replaces rin here.");
        let picture = CarriedPart { replaces: "your picture".into(), ..part(Part::Profile) };
        assert_eq!(words(picture), "The picture. Replaces your picture here.");
        assert_eq!(words(part(Part::Jimaku)), "For Japanese subtitles.");
        let choices = |replaces: &str| CarriedPart { count: 12, replaces: replaces.into(), ..part(Part::Choices) };
        assert_eq!(words(choices("")), "12 settings change.");
        assert_eq!(words(choices("1")), "12 settings change. Replaces 1 you changed here.");
        assert_eq!(words(choices("3")), "12 settings change. Replaces 3 you changed here.");
        assert_eq!(words(CarriedPart { same: true, ..choices("3") }), "Already the same here");
    }

    #[test]
    fn the_list_comes_by_itself_only_with_anilist() {
        let list = CarriedPart { count: 40, account: true, on: false, ..part(Part::List) };
        assert_eq!(about(&list, true), "Most comes with AniList. Tick for your notes and shows only MyAnimeList has.");
        let to_mal = CarriedPart { goes: "you".into(), goes_mal: "rin's MyAnimeList".into(), ..list.clone() };
        assert!(about(&to_mal, true).ends_with("only MyAnimeList has. Also goes to rin's MyAnimeList."));
        assert!(about(&list, false).starts_with("40 shows."));
        assert!(about(&CarriedPart { account: false, ..list.clone() }, true).starts_with("40 shows."));
        let parts = [part(Part::AniList), list];
        let (none, ticked) = (BTreeSet::new(), BTreeSet::from([Part::AniList]));
        assert!(signs_in(&parts, &ticked, &none) && signs_in(&parts, &none, &ticked));
        assert!(!signs_in(&parts, &none, &none));
        assert!(signs_in(&[CarriedPart { same: true, ..part(Part::AniList) }], &none, &none));
    }

    #[test]
    fn only_what_is_ticked_new_and_not_yet_copied_goes() {
        let parts = [
            part(Part::Sites),
            CarriedPart { same: true, ..part(Part::AniList) },
            CarriedPart { on: false, replaces: "2".into(), ..part(Part::Choices) },
        ];
        let mut ticked = usual_ticks(&parts);
        assert_eq!(ticked, BTreeSet::from([Part::Sites]));
        ticked.extend([Part::AniList, Part::Choices]);
        assert_eq!(to_copy(&parts, &ticked, &BTreeSet::new()), [Part::Sites, Part::Choices]);
        assert_eq!(to_copy(&parts, &ticked, &BTreeSet::from([Part::Sites])), [Part::Choices]);
    }

    #[test]
    fn the_window_follows_what_yoru_says() {
        let code = Carry { code: "K7Q-2MX".into(), ..at(CarryStage::Waiting) };
        assert_eq!(heard(&code, &mut 0), Heard::Goes(Stage::Code("K7Q-2MX".into())));
        assert_eq!(heard(&at(CarryStage::Asking), &mut 0), Heard::Goes(Stage::Asking));
        assert_eq!(heard(&at(CarryStage::Ready), &mut 0), Heard::Arrived);
        assert_eq!(heard(&at(CarryStage::Sent), &mut 0), Heard::Sent);
        let failed = Carry { problem: "Too old.".into(), ..at(CarryStage::Failed) };
        assert_eq!(heard(&failed, &mut 0), Heard::Stops("Too old.".into()));
        assert_eq!(heard(&at(CarryStage::Failed), &mut 0), Heard::Stops(STOPPED.into()));
        assert_eq!(heard(&at(CarryStage::Other), &mut 0), Heard::Stops(STOPPED.into()));
    }

    #[test]
    fn a_setup_that_never_arrives_is_given_up_on() {
        let mut waited = 0;
        for _ in 0..LONGEST_COMING {
            assert_eq!(heard(&at(CarryStage::Coming), &mut waited), Heard::Goes(Stage::Coming));
        }
        assert_eq!(heard(&at(CarryStage::Coming), &mut waited), Heard::Stops(NOTHING_CAME.into()));
    }

    #[test]
    fn devices_and_parts_are_named_the_way_people_say_them() {
        assert_eq!(device("Yoru app on Android"), "the Android device");
        assert_eq!(device("Yoru app on Windows"), "the Windows PC");
        assert_eq!(device("Yoru app"), "the other device");
        assert_eq!(device("Chrome on Linux"), "Chrome on Linux");
        assert_eq!((the("Mac"), the("")), ("the Mac".to_string(), "the other device".to_string()));
        assert_eq!(named(&BTreeSet::from([Part::AniList])), "AniList.");
        let three = BTreeSet::from([Part::Choices, Part::Sites, Part::AniList]);
        assert_eq!(named(&three), "Release sites, AniList, Settings.");
    }
}
