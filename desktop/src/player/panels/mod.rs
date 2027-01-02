#![allow(dead_code)]

mod about;
mod bits;
pub mod chat;
mod compose;
pub mod copy_out;
pub mod desk;
mod dock;
mod emoji;
mod faces;
mod info;
mod keeper;
pub mod kept;
pub mod keys;
mod marks;
mod menus;
pub mod over;
mod own_file;
pub mod room;
mod say;
mod skips;
#[cfg(all(test, feature = "driver"))]
mod stand;
pub mod start;
mod step;
mod stray;
mod tracks;
mod tune;
mod work;

use gpui::prelude::*;
use gpui::{
    Anchor, AnyView, App, Context, Entity, FocusHandle, Focusable, Global, KeyBinding, Pixels, Point, Role,
    SharedString, Window, actions, deferred, div, point, px,
};
use gpui_kit::TestSupportExt as _;

pub use desk::{Cannot, Desk, Did, Do, Facts, Moment, Playing, Track, Tracks, Words};
pub use tune::{Getting, getting};

use crate::look::{self, u};
use crate::nav;
use crate::parts::caption::{moves_window, window_buttons};
use crate::parts::grow::{self, Face, Place};
use crate::parts::{BAR, Space, layers, motion, on_phone};
use crate::rules::keys::{Action, Keymap};
use crate::server::rooms::RoomLink;
use crate::state::tabs::Shape;
use desk::{DELAY_STEP, SCALE, SCALES, SPEEDS, delay_words, stepped};
use dock::Dock;
use over::Over;
use room::Session;
use say::Say;

const GAP: f32 = 16.;
const TALLEST: f32 = 0.84;
const UNDER_BUTTONS: f32 = 56.;
const BESIDE_FROM: f32 = 1100.;
const PHONE_BESIDE_FROM: f32 = 600.;
const PHONE_SHARE: f32 = 0.45;
const PHONE_LEAST: f32 = 324.;
const LOW: f32 = 480.;
const VERY_LOW: f32 = 300.;
const LEAST_LEFT: f32 = 360.;
const LAYER: usize = 10;
const SLIDE: std::time::Duration = std::time::Duration::from_millis(240);
const STILL: f32 = 0.002;
const GONE: f32 = 0.02;
const UNDER_TITLE: f32 = 72.;

actions!(panels, [ClosePanel]);

struct Bound;

impl Global for Bound {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Tracks,
    Settings,
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    NotMine,
    Done,
    Said(SharedString),
}

enum Shown {
    Tracks(Entity<tracks::TracksPanel>),
    Settings(Entity<tune::TunePanel>),
}

struct Open {
    which: Which,
    view: Shown,
    focus: FocusHandle,
    before: Option<FocusHandle>,
}

pub struct Panels {
    desk: Entity<Desk>,
    session: Entity<Session>,
    open: Option<Open>,
    leaves: Option<Open>,
    info: Option<Entity<info::Info>>,
    info_leaves: Option<Entity<info::Info>>,
    slid: f32,
    dock: Entity<Dock>,
    say: Option<Entity<Say>>,
    say_leaves: Option<Entity<Say>>,
    keeper: Entity<keeper::Keeper>,
    over: Entity<Over>,
    below: f32,
    under: Option<f32>,
    alone: bool,
    home: Option<FocusHandle>,
    _step: Entity<step::Step>,
}

impl Panels {
    pub fn new(desk: Entity<Desk>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if !cx.has_global::<Bound>() {
            cx.set_global(Bound);
            cx.bind_keys([KeyBinding::new("escape", ClosePanel, Some("Panels"))]);
        }
        let session = room::session(cx);
        let dock = cx.new(|cx| Dock::new(desk.clone(), window, cx));
        cx.observe(&dock, |_, _, cx| cx.notify()).detach();
        cx.observe(&session, |panels, session, cx| {
            if session.read(cx).board().is_none() {
                (panels.say, panels.say_leaves) = (None, None);
            }
            cx.notify();
        })
        .detach();
        let keeper = cx.new(|cx| keeper::Keeper::new(desk.clone(), cx));
        let over = cx.new(Over::new);
        let step = cx.new(|cx| step::Step::new(desk.clone(), window, cx));
        cx.defer_in(window, |panels, window, cx| panels.home = window.focused(cx));
        cx.on_focus_lost(window, |panels, window, cx| panels.find_focus(window, cx)).detach();
        Self {
            desk,
            session,
            open: None,
            leaves: None,
            info: None,
            info_leaves: None,
            slid: 0.,
            dock,
            say: None,
            say_leaves: None,
            keeper,
            over,
            below: 0.,
            under: None,
            alone: false,
            home: None,
            _step: step,
        }
    }

    fn find_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let full = nav::yoru(cx).read(cx).desk.video().is_some_and(|video| video.shape == Shape::Full);
        if !full || layers::any(window, cx) {
            return;
        }
        if let Some(back) = window.focus_lost_restore_target(cx).or_else(|| self.home.clone()) {
            back.focus(window, cx);
        }
    }

    pub fn shows(&self, which: Which) -> bool {
        match which {
            Which::Info => self.info.is_some(),
            _ => self.open.as_ref().is_some_and(|open| open.which == which),
        }
    }

    pub fn holds_controls(&self) -> bool {
        self.open.is_some()
    }

    pub fn takes_the_bar(&self) -> bool {
        self.say.is_some()
    }

    pub fn dock_open(&self, cx: &App) -> bool {
        self.under.is_some() || self.dock.read(cx).open() && !self.alone
    }

    pub fn lists(&self, cx: &App) -> bool {
        self.dock_open(cx) && !self.dock.read(cx).chatting()
    }

    pub fn in_dock(&self, window: &Window, cx: &App) -> bool {
        self.dock_open(cx) && self.dock.read(cx).focused(window, cx)
    }

    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        let open = self.open.as_ref().is_some_and(|open| open.focus.contains_focused(window, cx));
        open || self.in_dock(window, cx)
    }

    fn docked(&self, cx: &App) -> bool {
        self.under.is_none() && self.dock_open(cx)
    }

    pub fn holds_buttons(&self, cx: &App) -> bool {
        self.docked(cx) || self.slid > STILL && self.under.is_none()
    }

    fn beside(&self, window: &Window) -> f32 {
        if self.under.is_none() && room_beside(window) { dock_width(window) * self.slid } else { 0. }
    }

    pub fn over_picture(&self, window: &Window) -> f32 {
        if self.under.is_some() || room_beside(window) || window_width(window) - dock_width(window) < LEAST_LEFT {
            return 0.;
        }
        dock_width(window) * self.slid
    }

    pub fn slide(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (f32, bool) {
        let docked = self.docked(cx);
        let slid = motion::slid("dock-slid", docked, SLIDE, window, cx);
        if slid != self.slid {
            self.slid = slid;
            cx.notify();
        }
        (self.beside(window), (STILL..1. - STILL).contains(&slid))
    }

    pub fn set_under(&mut self, under: Option<f32>, window: &mut Window, cx: &mut Context<Self>) {
        if self.under == under {
            return;
        }
        if self.under.is_some() != under.is_some() {
            self.dock.update(cx, |dock, cx| dock.stay(under.is_some(), window, cx));
        }
        self.under = under;
        self.dock.update(cx, |dock, cx| dock.starts_at(under.unwrap_or(0.), cx));
        cx.notify();
    }

    pub fn set_below(&mut self, height: f32, cx: &mut Context<Self>) {
        if self.below != height {
            self.below = height;
            cx.notify();
        }
    }

    pub fn last_message(&self, cx: &mut Context<Self>) -> Entity<Over> {
        self.over.update(cx, |over, cx| {
            over.quiet(false, cx);
            over.fit(0.9, 1, cx);
        });
        self.over.clone()
    }

    pub fn alone(&self) -> bool {
        self.alone
    }

    pub fn set_alone(&mut self, alone: bool, cx: &mut Context<Self>) {
        self.alone = alone;
        self.dock.update(cx, |dock, cx| dock.put_away(alone, cx));
        cx.notify();
    }

    pub fn toggle(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        if which == Which::Info {
            if !self.close_info(cx) {
                let info = cx.new(|cx| info::Info::new(self.desk.clone(), cx));
                cx.subscribe(&info, |panels, _, _: &info::Closed, cx| _ = panels.close_info(cx)).detach();
                (self.info, self.info_leaves) = (Some(info), None);
                cx.notify();
            }
            return;
        }
        let again = self.shows(which);
        self.close(window, cx);
        if again {
            return;
        }
        let desk = self.desk.clone();
        let (view, focus) = match which {
            Which::Tracks => {
                let keeper = self.keeper.clone();
                let view = cx.new(|cx| tracks::TracksPanel::new(desk, keeper, cx));
                let focus = view.focus_handle(cx);
                (Shown::Tracks(view), focus)
            }
            _ => {
                let view = cx.new(|cx| tune::TunePanel::new(desk, cx));
                let focus = view.focus_handle(cx);
                (Shown::Settings(view), focus)
            }
        };
        let before = window.focused(cx);
        focus.focus(window, cx);
        self.open = Some(Open { which, view, focus, before });
        cx.notify();
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.open.take() else { return false };
        if open.focus.contains_focused(window, cx)
            && let Some(before) = &open.before
        {
            before.focus(window, cx);
        }
        self.leaves = (!window.last_input_was_keyboard()).then_some(open);
        cx.notify();
        true
    }

    fn close_info(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(info) = self.info.take() else { return false };
        self.info_leaves = Some(info);
        cx.notify();
        true
    }

    pub fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.close(window, cx) || self.stop_saying(window, cx) {
            return true;
        }
        if self.dock_open(cx) && self.dock.update(cx, |dock, cx| dock.escape(window, cx)) {
            return true;
        }
        if self.under.is_none() && (self.in_dock(window, cx) || self.dock_open(cx) && !room_beside(window)) {
            self.dock.update(cx, |dock, cx| dock.hide(window, cx));
            cx.notify();
            return true;
        }
        self.close_info(cx)
    }

    pub fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let back = self.alone && self.dock.read(cx).open() && !self.dock.read(cx).chatting();
        self.set_alone(false, cx);
        if !back {
            self.dock.update(cx, |dock, cx| dock.toggle(window, cx));
        }
    }

    fn stop_saying(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(say) = self.say.take() else { return false };
        say.update(cx, |say, cx| say.leave(window, cx));
        self.say_leaves = (!window.last_input_was_keyboard()).then_some(say);
        cx.notify();
        true
    }

    fn start_saying(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock_open(cx) && self.dock.update(cx, |dock, cx| dock.type_in_chat(window, cx)) {
            return;
        }
        let say = cx.new(|cx| Say::new(window, cx));
        cx.subscribe_in(&say, window, |panels, _, _: &say::Finished, window, cx| {
            panels.stop_saying(window, cx);
        })
        .detach();
        (self.say, self.say_leaves) = (Some(say), None);
        cx.notify();
    }

    pub fn watch_together(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).seated() {
            self.set_alone(false, cx);
            self.dock.update(cx, |dock, cx| dock.show_chat(window, cx));
            return;
        }
        let desk = self.desk.clone();
        window.defer(cx, move |window, cx| start::open(&desk, window, cx));
    }

    pub fn arrive(&self, link: &RoomLink, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.read(cx).link() != Some(link) {
            let link = link.clone();
            window.defer(cx, move |window, cx| start::join(link, window, cx));
        }
    }

    pub fn in_room(&self, cx: &App) -> bool {
        self.session.read(cx).inside()
    }

    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        let said = self.say.as_ref().is_some_and(|say| say.read(cx).typing(window, cx));
        said || self.dock.read(cx).typing(window, cx)
    }

    pub fn picture_menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        menus::picture(self.desk.clone(), cx.entity(), at, window, cx);
    }

    pub fn key(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) -> Answer {
        let said = |words: String| Answer::Said(words.into());
        match action {
            Action::Info => self.toggle(Which::Info, window, cx),
            Action::Say if self.in_room(cx) => self.start_saying(window, cx),
            Action::Chat if self.in_room(cx) => {
                let back = self.alone;
                self.set_alone(false, cx);
                self.dock.update(cx, |dock, cx| match back {
                    true => dock.show_chat(window, cx),
                    false => dock.toggle_chat(window, cx),
                });
            }
            Action::MarkStart => return marks::start(&self.desk, cx).map_or(Answer::Done, said),
            Action::MarkEnd => return marks::end(&self.desk, cx).map_or(Answer::Done, said),
            Action::SubEarlier | Action::SubLater => {
                let by = if action == Action::SubLater { DELAY_STEP } else { -DELAY_STEP };
                let delay = self.desk.update(cx, |desk, cx| {
                    desk.set_delay(stepped(desk.delay, by), cx);
                    desk.delay
                });
                return said(format!("Subtitles {}", delay_words(delay)));
            }
            Action::SubBigger | Action::SubSmaller => {
                let scale = self.desk.read(cx).tune(cx).scale;
                let (next, name) = next_scale(scale, action == Action::SubBigger);
                self.desk.update(cx, |desk, cx| desk.device(SCALE, &next.to_string(), cx));
                return said(format!("Subtitles: {name}"));
            }
            Action::Slower | Action::Faster => {
                if self.in_room(cx) {
                    return said(crate::rules::room::NORMAL_SPEED.into());
                }
                if let Some(why) = self.desk.read(cx).cannot.speed.clone() {
                    return Answer::Said(why);
                }
                let speed = next_speed(self.desk.read(cx).speed, action == Action::Faster);
                self.desk.update(cx, |desk, cx| desk.set_speed(speed, cx));
                return said(format!("Speed {speed}×"));
            }
            Action::Voice => {
                if let Some(why) = self.desk.read(cx).cannot.sound.clone() {
                    return Answer::Said(why);
                }
                let (next, name) = match self.desk.read(cx).tune(cx).voice.as_str() {
                    "off" => ("medium", "medium"),
                    "medium" => ("high", "high"),
                    _ => ("off", "off"),
                };
                self.desk.update(cx, |desk, cx| desk.save("playback.voice", next, cx));
                return said(format!("Voice boost: {name}"));
            }
            _ => return Answer::NotMine,
        }
        Answer::Done
    }

    pub fn letter(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "a" => self.toggle(Which::Tracks, window, cx),
            "o" => self.toggle(Which::Settings, window, cx),
            "e" => self.toggle_dock(window, cx),
            "r" if self.desk.read(cx).cannot.release.is_none() => {
                self.desk.update(cx, |_, cx| cx.emit(Do::ChooseRelease));
            }
            "?" => keys::open(window, cx),
            _ => return false,
        }
        true
    }
}

pub fn dock_width(window: &Window) -> f32 {
    let wide = window_width(window);
    match on_phone() && beside_fits(wide, true) {
        true => (wide * PHONE_SHARE).clamp(PHONE_LEAST, 400.),
        false if Space::of(window).class == look::Class::XL => 480.,
        false => 400.,
    }
}

fn window_width(window: &Window) -> f32 {
    f32::from(window.viewport_size().width) * 16. / f32::from(window.rem_size())
}

fn window_height(window: &Window) -> f32 {
    f32::from(window.viewport_size().height) * 16. / f32::from(window.rem_size())
}

fn beside_fits(wide: f32, phone: bool) -> bool {
    wide >= if phone { PHONE_BESIDE_FROM } else { BESIDE_FROM }
}

fn room_beside(window: &Window) -> bool {
    beside_fits(window_width(window), on_phone())
}

fn cramped(tall: f32, writes: bool) -> (bool, bool) {
    (writes || tall < LOW, writes || tall < VERY_LOW)
}

fn messages_at(wide: f32, phone: bool, upright: bool) -> (f32, usize, f32) {
    match (upright, phone) {
        (true, _) => (1., 2, UNDER_BUTTONS),
        (_, true) => (1.15, over::ALL, UNDER_TITLE),
        _ => (super::bars::Room { wide, tall: 0. }.scale() * over::BIG, over::ALL, UNDER_TITLE),
    }
}

pub fn keymap(cx: &App) -> Keymap {
    Keymap::read(&kept::word(keys::KEYS, cx))
}

fn next_scale(scale: f64, bigger: bool) -> (f64, &'static str) {
    let (first, last) = (SCALES[0], SCALES[SCALES.len() - 1]);
    let found = match bigger {
        true => SCALES.into_iter().find(|step| step.0 > scale + 0.01).unwrap_or(last),
        false => SCALES.into_iter().rev().find(|step| step.0 < scale - 0.01).unwrap_or(first),
    };
    (found.0, found.2)
}

fn next_speed(speed: f64, faster: bool) -> f64 {
    match faster {
        true => SPEEDS.into_iter().find(|step| *step > speed + 0.01).unwrap_or(SPEEDS[SPEEDS.len() - 1]),
        false => SPEEDS.into_iter().rev().find(|step| *step < speed - 0.01).unwrap_or(SPEEDS[0]),
    }
}

impl Render for Panels {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let beside = self.beside(window);
        let docked = self.docked(cx);
        let height = window.viewport_size().height;
        let above = self.under.unwrap_or(UNDER_BUTTONS);
        let taken = window.rem_size() * ((GAP + self.below + above) / 16.);
        let tall = (height * if self.under.is_some() { 1. } else { TALLEST }).min(height - taken);
        let widest = window.viewport_size().width - window.rem_size() * (beside / 16.) - px(2. * GAP);
        let two = window_width(window) - beside >= 1000.;
        let by_key = window.last_input_was_keyboard();
        let mut part = |which: Which, stays: bool, by_key: bool, cx: &mut Context<Self>| {
            let grown = motion::grown(("panel-here", which as usize), stays, window, cx);
            if stays && by_key { 1. } else { grown }
        };
        let here = self.open.as_ref().map(|open| open.which);
        let up = here.map_or(0., |which| part(which, true, by_key, cx));
        let goes = self.leaves.as_ref().map(|open| open.which).filter(|which| here != Some(*which));
        let down = goes.map_or(0., |which| part(which, false, false, cx));
        if down < GONE {
            self.leaves = None;
        }
        let read = self.info.as_ref().map_or(0., |_| part(Which::Info, true, by_key, cx));
        let unread = self.info_leaves.as_ref().map_or(0., |_| part(Which::Info, false, false, cx));
        if unread < GONE || self.info.is_some() {
            self.info_leaves = None;
        }
        let one = |units: f32| window.rem_size() * (units / 16.);
        let screen = window.viewport_size();
        let at = point(screen.width - one(GAP + beside), screen.height - one(GAP + self.below));
        let place = Place::Beside { anchor: Anchor::BottomRight, at, margin: px(0.) };
        let round = one(12.);
        let all = [(self.open.as_ref(), up, true), (self.leaves.as_ref(), down, false)];
        let open: Vec<_> = all
            .into_iter()
            .filter_map(|(open, up, stays)| {
                let open = open?;
                let face = Face { fill: look.float, line: look.line, round, shadow: look.floating() };
                let (name, width, view) = match &open.view {
                    Shown::Tracks(view) => {
                        view.update(cx, |view, _| view.two_columns(two));
                        ("Audio & subtitles", if two { 680. } else { 400. }, AnyView::from(view.clone()))
                    }
                    Shown::Settings(view) => ("Settings", 400., AnyView::from(view.clone())),
                };
                let body = div()
                    .id("panel")
                    .role(Role::Dialog)
                    .aria_label(name)
                    .occlude()
                    .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .opacity(grow::words(up, stays))
                    .w(u(width))
                    .max_w(widest)
                    .max_h(tall)
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .text_color(look.text)
                    .child(view)
                    .when(!stays, |body| body.child(div().absolute().inset_0().occlude()))
                    .test_support();
                Some(grow::grow(("panel-grow", open.which as usize), place, up, face, body).stays(stays))
            })
            .collect();
        let info = self.info.clone().map(|info| (info, read)).or(self.info_leaves.clone().map(|info| (info, unread)));
        let info = info.map(|(info, part)| {
            let part = part.clamp(0., 1.);
            div().absolute().left(u(GAP - 12. * (1. - part))).top(u(72.)).opacity(part).child(info)
        });
        let wide = dock_width(window);
        let aside = wide * (1. - self.slid);
        let dock = self.holds_buttons(cx).then(|| {
            div()
                .id("dock")
                .occlude()
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .absolute()
                .top_0()
                .right(u(-aside))
                .bottom_0()
                .w(u(wide))
                .max_w(window.viewport_size().width)
                .bg(look.float)
                .border_l_1()
                .border_color(look.line)
                .text_color(look.text)
                .flex()
                .flex_col()
                .when(!window.is_fullscreen() && !on_phone(), |all| {
                    let buttons = window_buttons(look.body, look.control, |_, _| {}, window, cx);
                    let drag = moves_window(div().id("dock-drag").h_full().flex_1());
                    let buttons = div().absolute().top_0().right(u(aside)).child(buttons);
                    all.child(div().relative().flex().flex_none().h(u(BAR)).child(drag).child(buttons))
                })
                .child(div().flex_1().min_h_0().w_full().child(self.dock.clone()))
                .into_any_element()
        });
        let dock = dock.or_else(|| {
            let under = self.under?;
            let sheet = div()
                .id("dock")
                .occlude()
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .absolute()
                .top(u(under))
                .left_0()
                .right_0()
                .bottom_0();
            Some(sheet.bg(look.page).text_color(look.text).child(self.dock.clone()).into_any_element())
        });
        let says = self.say.is_some();
        let come = motion::grown("say-here", says, window, cx).clamp(0., 1.);
        if !says && come < GONE {
            self.say_leaves = None;
        }
        let come = match (says, self.say_leaves.is_some()) {
            (true, _) if by_key => 1.,
            (false, false) => 0.,
            _ => come,
        };
        let say = self.say.clone().or(self.say_leaves.clone()).map(|say| {
            let spot = div().absolute().left(u(GAP)).right(u(GAP + beside)).bottom(u(GAP - 12. * (1. - come)));
            let seen = if says { come } else { (come * 2. - 1.).max(0.) };
            spot.flex()
                .justify_center()
                .opacity(seen)
                .child(say)
                .when(!says, |spot| spot.child(div().absolute().inset_0().occlude()))
        });
        let quiet = (self.under.is_some() || docked) && self.dock.read(cx).chatting();
        let (size, most, from_top) = messages_at(window_width(window) - beside, on_phone(), self.under.is_some());
        self.over.update(cx, |over, cx| {
            over.quiet(quiet, cx);
            over.fit(size, most, cx);
        });
        let place = div().absolute().top(u(from_top)).left(u(GAP)).right(u(GAP + beside)).flex().justify_end();
        let over = place.child(self.over.clone());
        div()
            .key_context("Panels")
            .absolute()
            .inset_0()
            .on_action(cx.listener(|panels, _: &ClosePanel, window, cx| {
                if !panels.escape(window, cx) {
                    cx.propagate();
                }
            }))
            .child(deferred(over).with_priority(LAYER))
            .children(dock.map(|dock| deferred(dock).with_priority(LAYER + 1)))
            .children(info.map(|info| deferred(info).with_priority(LAYER + 2)))
            .children(say.map(|say| deferred(say).with_priority(LAYER + 2)))
            .children(open.into_iter().map(|open| deferred(open).with_priority(LAYER + 3)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_over_the_video_grow_with_the_picture() {
        assert_eq!(messages_at(1707., false, false), (over::BIG, over::ALL, UNDER_TITLE));
        assert_eq!(messages_at(2560., false, false).0, 1.25 * over::BIG);
        assert_eq!(messages_at(393., true, true), (1., 2, UNDER_BUTTONS));
        assert_eq!(messages_at(805., true, false).1, over::ALL);
    }

    #[test]
    fn a_short_panel_gives_its_room_to_the_messages() {
        assert_eq!((cramped(900., false), cramped(900., true)), ((false, false), (true, true)));
        assert_eq!((cramped(400., false), cramped(280., false)), ((true, false), (true, true)));
    }

    #[test]
    fn sizes_and_speeds_stop_at_their_ends() {
        assert_eq!(next_scale(1., true), (1.15, "Large"));
        assert_eq!(next_scale(1.5, true), (1.5, "Largest"));
        assert_eq!(next_scale(0.75, false), (0.75, "Extra small"));
        assert_eq!(next_scale(1.05, false), (1., "Medium"));
        assert_eq!((next_speed(1., true), next_speed(2., true)), (1.25, 2.));
        assert_eq!((next_speed(1., false), next_speed(0.75, false)), (0.75, 0.75));
    }
}
