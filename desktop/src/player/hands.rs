use std::time::Duration;

use gpui::{
    ClickEvent, Context, Focusable as _, KeyDownEvent, KeyUpEvent, MouseMoveEvent, PinchEvent, Pixels, Point,
    ScrollDelta, ScrollEvent, ScrollSource, SharedString, Task, TouchPhase, Window,
};

use super::Player;
use super::core::clock;
use crate::pages;
use crate::parts::touch::{Touch, Toucher};
use crate::parts::{layers, on_phone};
use crate::player::panels::{Answer, Did, Words, keymap};
use crate::rules::keys::{Action, Heard, Modifiers, Press};
use crate::rules::library::clock_time;
use crate::rules::watching::By;
use crate::state::places::{Downloads, Place};
use crate::system::shell;

const HOLD: Duration = Duration::from_millis(450);
const LONGEST_HOLD: Duration = Duration::from_secs(60);
const SLOP: f32 = 12.;
const SWIPE: f32 = 70.;
const ACROSS: f32 = 120.;
const EDGE: f32 = 0.33;
const SLIDE: f32 = 0.7;
const TAP_AGAIN: i64 = 300;
const RUN: i64 = 700;
pub const ADDS_UP: Duration = Duration::from_millis(1200);
pub const JUMP: f64 = 5.;
const FAR_JUMP: f64 = 10.;
const MINUTE: f64 = 60.;
const LAST: f64 = 1.;
const LOUDER: f32 = 0.1;
const WHEEL: f32 = 0.05;
const ROLL: f32 = 40.;
const ROLL_AGAIN: i64 = 250;
const QUIET: f32 = 0.1;
const UNMUTED: f32 = 0.5;
const PINCH_OUT: f32 = 1.25;
const PINCH_IN: f32 = 0.8;
const FAST_WORDS: &str = "2× while held";
const NO_SUBTITLES: &str = "This release has no subtitles";

type Spot = (f32, f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Does {
    #[default]
    Nothing,
    Fast,
    Scrub(f64),
    Slide {
        left: bool,
        at: f32,
    },
    Swipe,
    Spent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moves {
    Nothing,
    Scrub(f64),
    Slide { left: bool, by: f32 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lift {
    Tap,
    Scrub(f64),
    Swipe { down: bool },
    Fast,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finger {
    from: Spot,
    at: Spot,
    touch: bool,
    slides: bool,
    does: Does,
}

impl Finger {
    pub fn new(at: Spot, touch: bool) -> Self {
        Self { from: at, at, touch, slides: false, does: Does::Nothing }
    }

    pub fn with_slides(self, slides: bool) -> Self {
        Self { slides, ..self }
    }

    fn slide(&self, wide: f32) -> Option<Does> {
        let part = self.from.0 / wide.max(1.);
        let edge = self.slides && !(EDGE..1. - EDGE).contains(&part);
        edge.then_some(Does::Slide { left: part < 0.5, at: self.at.1 })
    }

    pub fn moves(&mut self, at: Spot, room: Spot) -> Moves {
        self.at = at;
        let (across, down) = (at.0 - self.from.0, at.1 - self.from.1);
        if self.does == Does::Nothing && across.hypot(down) > SLOP {
            self.does = match self.touch {
                true if across.abs() > down.abs() * 1.5 => Does::Scrub(0.),
                true if down.abs() > across.abs() * 1.5 => self.slide(room.0).unwrap_or(Does::Swipe),
                _ => Does::Spent,
            };
        }
        match &mut self.does {
            Does::Scrub(by) => {
                *by = f64::from(across / room.0.max(1.) * ACROSS);
                Moves::Scrub(*by)
            }
            Does::Slide { left, at: was } => {
                let by = (std::mem::replace(was, at.1) - at.1) / (room.1.max(1.) * SLIDE);
                Moves::Slide { left: *left, by }
            }
            _ => Moves::Nothing,
        }
    }

    pub fn is_held(&mut self) -> bool {
        let still = self.does == Does::Nothing;
        if still {
            self.does = Does::Fast;
        }
        still
    }

    pub fn lifts(self) -> Lift {
        let down = self.at.1 - self.from.1;
        match self.does {
            Does::Nothing => Lift::Tap,
            Does::Fast => Lift::Fast,
            Does::Scrub(by) => Lift::Scrub(by),
            Does::Swipe if down.abs() > SWIPE => Lift::Swipe { down: down > 0. },
            Does::Spent if !self.touch => Lift::Tap,
            _ => Lift::Nothing,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tapped {
    Once,
    MaybeTwice,
    Jump { back: bool, total: i64 },
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Taps {
    last: Option<(i64, f32)>,
    run: Option<(i64, bool, i64)>,
}

impl Taps {
    pub fn tap(&mut self, part: f32, now: i64) -> Tapped {
        let back = part < 0.35;
        if !back && part <= 0.65 {
            *self = Self::default();
            return Tapped::Once;
        }
        let going = self.run.filter(|(at, was, _)| *was == back && now - at < RUN);
        let twice = self.last.is_some_and(|(at, x)| now - at < TAP_AGAIN && (x - part).abs() < 0.2);
        if going.is_none() && !twice {
            self.last = Some((now, part));
            return Tapped::MaybeTwice;
        }
        let total = going.map_or(0, |(.., total)| total) + JUMP as i64;
        *self = Self { last: None, run: Some((now, back, total)) };
        Tapped::Jump { back, total }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steps {
    at: i64,
    from: f64,
    to: f64,
    back: bool,
}

impl Steps {
    pub fn add(&mut self, by: f64, seconds: f64, length: f64, now: i64) -> f64 {
        let goes_on = self.at != 0 && now - self.at < ADDS_UP.as_millis() as i64;
        let (from, at) = if goes_on { (self.from, self.to) } else { (seconds, seconds) };
        let to = (at + by).max(0.);
        let to = if length > 0. { to.min(length) } else { to };
        *self = Self { at: now.max(1), from, to, back: by < 0. };
        to
    }

    pub fn forget(&mut self) {
        self.at = 0;
    }

    pub fn total(&self) -> f64 {
        self.to - self.from
    }

    pub fn back(&self) -> bool {
        let total = self.total().round();
        if total == 0. { self.back } else { total < 0. }
    }

    pub fn count(&self) -> String {
        count_words(self.total())
    }

    pub fn words(&self) -> String {
        moved_words(self.total(), self.to)
    }
}

fn count_words(by: f64) -> String {
    let by = by.round();
    let sign = match by {
        by if by > 0. => "+",
        by if by < 0. => "−",
        _ => "",
    };
    format!("{sign}{}", by.abs())
}

pub fn moved_words(by: f64, to: f64) -> String {
    format!("{} s · {}", count_words(by), clock_time(to))
}

pub fn volume_after(volume: f32, muted: bool, by: f32) -> f32 {
    let from = if muted { 0. } else { volume };
    (((from + by) * 100.).round() / 100.).clamp(0., 1.)
}

pub fn unmuted(volume: f32, muted: bool, before: Option<f32>) -> (f32, bool) {
    let silent = muted || volume == 0.;
    if let Some(before) = before.filter(|_| silent) {
        return (before, false);
    }
    (if silent && volume < QUIET { UNMUTED } else { volume }, !silent)
}

pub fn frame_after(at: f64, length: f64, fps: f64, forward: bool) -> f64 {
    let one = if fps > 0. { 1. / fps } else { 0. };
    let to = (at + if forward { one } else { -one }).max(0.);
    if length > 0. { to.min(length) } else { to }
}

pub fn turned(volume: f32, muted: bool, by: f32) -> (f32, bool) {
    let stays = muted && by < 0.;
    (volume_after(volume, muted && !stays, by), stays)
}

fn volume_words(volume: f32, muted: bool) -> String {
    if muted { "Muted".into() } else { format!("Volume {}%", (volume * 100.).round()) }
}

pub fn next_words(all: &[(Words, SharedString)], shown: Words) -> Option<&(Words, SharedString)> {
    let at = all.iter().position(|(words, _)| *words == shown);
    all.get(at.map_or(0, |at| at + 1))
}

#[cfg(windows)]
fn by_touch() -> bool {
    const TOUCH: isize = 0xFF51_5780;
    let told = unsafe { windows::Win32::UI::WindowsAndMessaging::GetMessageExtraInfo() };
    told.0 & 0xFFFF_FF80 == TOUCH
}

#[cfg(not(windows))]
fn by_touch() -> bool {
    false
}

#[derive(Default)]
pub struct Hands {
    finger: Option<Finger>,
    holding: Option<Task<()>>,
    tapping: Option<Task<()>>,
    taps: Taps,
    pub steps: Steps,
    pub stepped: Option<std::time::Instant>,
    pub aside: bool,
    pub toucher: Toucher,
    pub room: Spot,
    pub clear: f32,
    pub on_picture: bool,
    pub shrinks: bool,
    pointer: Option<Point<Pixels>>,
    pinch: Option<f32>,
    slid: Option<f32>,
    rolled: Rolled,
    swallows: bool,
    swallowed: bool,
    fast: bool,
}

impl Hands {
    pub fn held_by_finger(&self) -> bool {
        self.toucher.is_held()
    }
}

fn pinched(scale: f32) -> Option<bool> {
    match scale {
        _ if scale > PINCH_OUT => Some(true),
        _ if scale < PINCH_IN => Some(false),
        _ => None,
    }
}

pub fn press_of(event: &KeyDownEvent) -> Press {
    let held = &event.keystroke.modifiers;
    let modifiers = Modifiers { shift: held.shift, ctrl: held.control, alt: held.alt, win: held.platform };
    Press::new(&event.keystroke.key, event.keystroke.key_char.as_deref(), modifiers, event.is_held)
}

impl Player {
    fn go_there(&mut self, to: f64, cx: &mut Context<Self>) {
        let was_over = self.core.read(cx).over();
        self.core.update(cx, |core, cx| core.seek(to, cx));
        self.did(Did::Sought(to), cx);
        let core = self.core.read(cx);
        if was_over && !core.over() && !core.room().follows() {
            self.did(Did::Played, cx);
        }
    }

    pub fn seek_to(&mut self, to: f64, cx: &mut Context<Self>) {
        self.hands.steps.forget();
        self.jumping = false;
        self.go_there(to, cx);
        self.wake(cx);
    }

    pub fn step(&mut self, by: f64, cx: &mut Context<Self>) {
        let status = self.core.read(cx).seen();
        if status.length <= 0. {
            return;
        }
        let to = self.hands.steps.add(by, status.seconds, status.length, clock());
        self.go_there(to, cx);
        self.notice = None;
        self.hands.stepped = Some(std::time::Instant::now());
        self.hands.aside = on_phone();
        self.jumping = true;
        self.jumped = cx.spawn(async move |player, cx| {
            cx.background_executor().timer(ADDS_UP).await;
            player
                .update(cx, |player, cx| {
                    player.jumping = false;
                    cx.notify();
                })
                .ok();
        });
        self.wake(cx);
        cx.notify();
    }

    fn step_frame(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.press_play(false, cx);
        let core = self.core.read(cx);
        core.with_screen(|screen| screen.step_frame(forward));
        let (status, fps) = (core.status(), self.desk.read(cx).facts.fps);
        let to = frame_after(status.seconds, status.length, fps, forward);
        self.did(Did::Sought(to), cx);
        self.wake(cx);
    }

    fn louder(&mut self, by: f32, cx: &mut Context<Self>) {
        let (volume, muted) = self.core.read(cx).volume();
        let (volume, muted) = turned(volume, muted, by);
        self.set_volume(volume, muted, cx);
        self.say(volume_words(volume, muted), cx);
    }

    pub fn mute(&mut self, cx: &mut Context<Self>) {
        let core = self.core.read(cx);
        let (volume, muted) = core.volume();
        let (volume, muted) = unmuted(volume, muted, core.loud_on_tv());
        self.set_volume(volume, muted, cx);
        self.say(volume_words(volume, muted), cx);
        self.wake(cx);
    }

    fn turn_words(&mut self, cx: &mut Context<Self>) {
        let desk = self.desk.read(cx);
        let all = desk.all_words();
        if all.is_empty() {
            if desk.tracks.ready {
                self.say(NO_SUBTITLES, cx);
            }
            return;
        }
        let next = next_words(&all, desk.tracks.shown);
        let shown = next.map_or(Words::Off, |(words, _)| *words);
        let words = next.map_or("Subtitles off".into(), |(_, name)| format!("Subtitles: {name}"));
        self.desk.update(cx, |desk, cx| desk.show_words(shown, cx));
        self.say(words, cx);
    }

    pub fn tenth(&mut self, tenth: u8, cx: &mut Context<Self>) {
        let length = self.core.read(cx).seen().length;
        if length > 0. {
            self.seek_to(length * f64::from(tenth) / 10., cx);
        }
    }

    pub fn fast(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.hands.fast == on {
            return;
        }
        if !self.core.update(cx, |core, _| core.set_fast(on)) {
            return;
        }
        self.hands.fast = on;
        if on {
            self.say_for(FAST_WORDS, LONGEST_HOLD, cx);
        } else if self.notice.as_deref() == Some(FAST_WORDS) {
            self.notice = None;
            cx.notify();
        }
    }

    pub fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Play => self.play_pause(cx),
            Action::Back5 => self.step(-JUMP, cx),
            Action::Forward5 => self.step(JUMP, cx),
            Action::Back10 => self.step(-FAR_JUMP, cx),
            Action::Forward10 => self.step(FAR_JUMP, cx),
            Action::FrameBack => self.step_frame(false, cx),
            Action::FrameForward => self.step_frame(true, cx),
            Action::VolumeUp => self.louder(LOUDER, cx),
            Action::VolumeDown => self.louder(-LOUDER, cx),
            Action::Mute => self.mute(cx),
            Action::Skip => {
                self.skip(cx);
            }
            Action::Next => self.next(By::Key, cx),
            Action::Previous => self.previous(cx),
            Action::FullScreen => self.full_screen(window, cx),
            Action::Focus => self.focus_only(window, cx),
            Action::Subtitles => self.turn_words(cx),
            Action::Screenshot => self.screenshot(cx),
            other => match self.panels.update(cx, |panels, cx| panels.key(other, window, cx)) {
                Answer::Said(words) => self.say(words, cx),
                Answer::Done | Answer::NotMine => {}
            },
        }
        self.wake(cx);
    }

    fn on_a_control(&self, window: &Window, cx: &Context<Self>) -> bool {
        !self.focus.is_focused(window) && !self.seek.focus_handle(cx).is_focused(window) && window.focused(cx).is_some()
    }

    fn named_key(&mut self, press: &Press, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let length = self.core.read(cx).seen().length;
        let letter = press.letter();
        match press.key.as_str() {
            "PageUp" => self.step(MINUTE, cx),
            "PageDown" => self.step(-MINUTE, cx),
            "Home" => self.seek_to(0., cx),
            "End" if length > 0. => self.seek_to((length - LAST).max(0.), cx),
            "End" => {}
            "Backspace" => self.leave(window, cx),
            "Enter" if self.core.read(cx).ended() => self.answer_end(window, cx),
            "Enter" => return self.skip(cx),
            "/" => pages::search::open(window, cx),
            _ if letter == "d" => self.go_to(Place::Downloads(Downloads::default()), window, cx),
            _ if !press.command => {
                if letter == "w" {
                    self.own_window(window, cx);
                    return true;
                }
                return self.panels.update(cx, |panels, cx| panels.letter(&letter, window, cx));
            }
            _ => return false,
        }
        true
    }

    pub fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.panels.read(cx).typing(window, cx) || layers::any(window, cx) {
            return;
        }
        let press = press_of(event);
        let presses = matches!(press.key.as_str(), " " | "Enter");
        if presses && self.on_a_control(window, cx) {
            self.wake(cx);
            return;
        }
        let keys = keymap(cx);
        if keys.player_only() && self.panels.read(cx).focused(window, cx) {
            return;
        }
        match keys.hear(&press) {
            Some(Heard::Do(action)) => self.act(action, window, cx),
            Some(Heard::HoldFast) => self.fast(true, cx),
            Some(Heard::Tenth(tenth)) => self.tenth(tenth, cx),
            None if press.held || press.command => return,
            None if self.named_key(&press, window, cx) => self.wake(cx),
            None => return,
        }
        cx.stop_propagation();
    }

    pub fn key_up(&mut self, _: &KeyUpEvent, cx: &mut Context<Self>) {
        self.fast(false, cx);
    }

    pub fn leaves_picture(&mut self, cx: &mut Context<Self>) {
        self.hands.finger = None;
        self.lets_go(cx);
    }

    pub fn lets_go(&mut self, cx: &mut Context<Self>) {
        self.hands.holding = None;
        self.fast(false, cx);
    }

    pub fn moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.seek.update(cx, |seek, cx| seek.drag(event.position.x, cx));
        let before = self.hands.pointer.replace(event.position);
        if before != Some(event.position) {
            self.wake(cx);
        }
    }

    pub fn by_finger(&mut self, touch: Touch, window: &mut Window, cx: &mut Context<Self>) {
        match touch {
            Touch::Down(at) => self.glass_down(at, true, window, cx),
            Touch::Move(at) => self.glass_move(at, cx),
            Touch::Up(_) => {
                self.glass_up(window, cx);
                self.hands.swallows = false;
            }
            Touch::Lost => {
                self.hands.finger = None;
                self.lets_go(cx);
            }
        }
    }

    pub fn glass_down(&mut self, at: Point<Pixels>, touch: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.touched(cx);
        let volume = std::mem::take(&mut self.volume_open);
        self.hands.swallows = self.panels.update(cx, |panels, cx| panels.close(window, cx)) || volume;
        let slides = on_phone() && self.fills(window);
        self.hands.finger = Some(Finger::new(spot(at), touch || by_touch()).with_slides(slides));
        self.hands.holding = Some(cx.spawn(async move |player, cx| {
            cx.background_executor().timer(HOLD).await;
            player
                .update(cx, |player, cx| {
                    let can = player.core.read(cx).can_go_fast();
                    if can && player.hands.finger.as_mut().is_some_and(Finger::is_held) {
                        player.fast(true, cx);
                    }
                })
                .ok();
        }));
        cx.notify();
    }

    pub fn glass_hover(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        self.seek.update(cx, |seek, cx| seek.drag(event.position.x, cx));
        let touched = self.hands.finger.is_some_and(|finger| finger.touch);
        if !touched {
            self.moved(event, cx);
        }
        self.glass_move(event.position, cx);
    }

    fn glass_move(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let room = self.hands.room;
        let Some(moves) = self.hands.finger.as_mut().map(|finger| finger.moves(spot(at), room)) else { return };
        match moves {
            Moves::Nothing => {}
            Moves::Scrub(by) => {
                let status = self.core.read(cx).seen();
                if status.length > 1. {
                    let to = (status.seconds + by).clamp(0., status.length - 1.);
                    self.say(moved_words(by, to), cx);
                }
            }
            Moves::Slide { left, by } => {
                let (name, level) =
                    if left { ("Brightness", shell::brighter(by)) } else { ("Volume", shell::louder(by)) };
                if let Some(level) = level {
                    self.say(format!("{name} {}%", (level * 100.).round()), cx);
                }
            }
        }
    }

    pub fn pinch(&mut self, event: &PinchEvent, cx: &mut Context<Self>) {
        match event.phase {
            TouchPhase::Started => {
                (self.hands.finger, self.hands.tapping) = (None, None);
                self.lets_go(cx);
                self.hands.pinch = Some(1.);
            }
            TouchPhase::Moved => {
                let Some(scale) = self.hands.pinch.map(|scale| scale * (1. + event.delta)) else { return };
                let asked = pinched(scale);
                self.hands.pinch = asked.is_none().then_some(scale);
                if let Some(fill) = asked {
                    self.fill_screen(fill, cx);
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => self.hands.pinch = None,
        }
    }

    fn fill_screen(&mut self, fill: bool, cx: &mut Context<Self>) {
        let desk = self.desk.read(cx);
        if desk.cannot.fill.is_some() || desk.tune(cx).fill == fill {
            return;
        }
        self.desk.update(cx, |desk, cx| desk.own(|own| own.fill = fill, cx));
        self.say(if fill { "Filling the screen" } else { "Whole picture" }, cx);
    }

    pub fn glass_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.seek.update(cx, |seek, cx| seek.let_go(cx));
        self.hands.holding = None;
        let Some(finger) = self.hands.finger.take() else { return };
        self.fast(false, cx);
        let lift = finger.lifts();
        if finger.touch && self.hands.swallows && lift == Lift::Tap {
            return;
        }
        self.hands.swallows |= finger.touch || lift != Lift::Tap;
        if !finger.touch {
            return;
        }
        match lift {
            Lift::Scrub(by) => {
                let status = self.core.read(cx).seen();
                if status.length > 1. {
                    self.seek_to((status.seconds + by).clamp(0., status.length - 1.), cx);
                }
            }
            Lift::Swipe { down } => self.swiped(down, window, cx),
            Lift::Tap => self.tap(finger.at.0 / self.hands.room.0.max(1.), cx),
            Lift::Fast | Lift::Nothing => {}
        }
    }

    fn swiped(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        let filled = if on_phone() { self.fills(window) } else { super::filled(window, cx) };
        match (filled, down) {
            (true, true) | (false, false) => self.full_screen(window, cx),
            (false, true) => self.leave(window, cx),
            (true, false) => {}
        }
    }

    pub fn slid(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.touch_phase == TouchPhase::Started {
            self.hands.slid = (event.source == ScrollSource::Touch).then_some(0.);
        }
        let Some(slid) = &mut self.hands.slid else { return };
        *slid += f32::from(event.delta.pixel_delta(window.line_height()).y);
        let down = *slid > 0.;
        if slid.abs() > SWIPE {
            self.hands.slid = None;
            self.swiped(down, window, cx);
        }
    }

    fn tap(&mut self, part: f32, cx: &mut Context<Self>) {
        match self.hands.taps.tap(part, clock()) {
            Tapped::Once => self.turn_controls(cx),
            Tapped::MaybeTwice => {
                self.hands.tapping = Some(cx.spawn(async move |player, cx| {
                    cx.background_executor().timer(Duration::from_millis(TAP_AGAIN as u64)).await;
                    player.update(cx, |player, cx| player.turn_controls(cx)).ok();
                }));
            }
            Tapped::Jump { back, .. } => {
                self.hands.tapping = None;
                self.step(if back { -JUMP } else { JUMP }, cx);
                self.hands.aside = true;
            }
        }
    }

    pub fn glass_click(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let swallows = std::mem::take(&mut self.hands.swallows);
        let partner = std::mem::replace(&mut self.hands.swallowed, swallows) && event.click_count() == 2;
        if swallows || partner || self.core.read(cx).ended() || !event.standard_click() {
            return;
        }
        self.play_pause(cx);
        if event.click_count() == 2 {
            self.full_screen(window, cx);
        }
    }

    pub fn wheel(&mut self, by: ScrollDelta, window: &Window, cx: &mut Context<Self>) {
        let (across, up) = match by {
            ScrollDelta::Pixels(by) => {
                let one = ROLL * f32::from(window.rem_size()) / 16.;
                (f32::from(by.x) / one, f32::from(by.y) / one)
            }
            ScrollDelta::Lines(by) | ScrollDelta::Pages(by) => (by.x.clamp(-1., 1.), by.y.clamp(-1., 1.)),
        };
        let steps = self.hands.rolled.roll(across, up, clock());
        if steps == 0. {
            return;
        }
        self.touched(cx);
        self.louder(WHEEL * steps, cx);
        self.wake(cx);
    }
}

#[derive(Default)]
struct Rolled {
    by: f32,
    at: i64,
}

impl Rolled {
    fn roll(&mut self, across: f32, up: f32, now: i64) -> f32 {
        if now - std::mem::replace(&mut self.at, now) > ROLL_AGAIN || self.by * up < 0. {
            self.by = 0.;
        }
        if across.abs() > up.abs() {
            return 0.;
        }
        self.by += up;
        let steps = self.by.trunc();
        self.by -= steps;
        steps
    }
}

fn spot(at: Point<Pixels>) -> Spot {
    (at.x.into(), at.y.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Spot = (1200., 500.);

    fn dragged(touch: bool, to: Spot) -> (Option<f64>, Lift) {
        let mut finger = Finger::new((500., 300.), touch);
        let scrubbed = match finger.moves(to, ROOM) {
            Moves::Scrub(by) => Some(by),
            _ => None,
        };
        (scrubbed, finger.lifts())
    }

    #[test]
    fn a_pinch_fills_the_screen_only_when_it_is_meant() {
        assert_eq!([1.3, 1.2, 1., 0.85, 0.7].map(pinched), [Some(true), None, None, None, Some(false)]);
    }

    #[test]
    fn a_finger_at_the_sides_turns_the_light_and_the_sound() {
        let mut finger = Finger::new((100., 300.), true).with_slides(true);
        assert_eq!(finger.moves((101., 280.), ROOM), Moves::Slide { left: true, by: 0. });
        assert_eq!(finger.moves((101., 245.), ROOM), Moves::Slide { left: true, by: 0.1 });
        assert_eq!(finger.lifts(), Lift::Nothing);
        let mut finger = Finger::new((1100., 300.), true).with_slides(true);
        assert_eq!(finger.moves((1100., 320.), ROOM), Moves::Slide { left: false, by: 0. });
        let mut finger = Finger::new((600., 300.), true).with_slides(true);
        assert_eq!(finger.moves((600., 400.), ROOM), Moves::Nothing);
        assert_eq!(finger.lifts(), Lift::Swipe { down: true });
    }

    #[test]
    fn a_finger_scrubs_two_minutes_across() {
        assert_eq!(dragged(true, (620., 305.)), (Some(12.), Lift::Scrub(12.)));
        assert_eq!(dragged(true, (380., 305.)), (Some(-12.), Lift::Scrub(-12.)));
        assert_eq!(dragged(true, (508., 303.)), (None, Lift::Tap));
    }

    #[test]
    fn a_swipe_needs_its_length() {
        assert_eq!(dragged(true, (505., 400.)).1, Lift::Swipe { down: true });
        assert_eq!(dragged(true, (505., 200.)).1, Lift::Swipe { down: false });
        assert_eq!(dragged(true, (505., 340.)).1, Lift::Nothing);
    }

    #[test]
    fn a_mouse_never_scrubs_and_still_clicks_after_a_small_slide() {
        assert_eq!(dragged(false, (620., 305.)), (None, Lift::Tap));
        let mut finger = Finger::new((0., 0.), false);
        finger.moves((30., 0.), ROOM);
        assert!(!finger.is_held());
        let mut finger = Finger::new((0., 0.), false);
        assert!(finger.is_held());
        assert_eq!(finger.lifts(), Lift::Fast);
    }

    #[test]
    fn taps_on_a_side_add_up() {
        let mut taps = Taps::default();
        assert_eq!(taps.tap(0.5, 1000), Tapped::Once);
        assert_eq!(taps.tap(0.9, 2000), Tapped::MaybeTwice);
        assert_eq!(taps.tap(0.88, 2200), Tapped::Jump { back: false, total: 5 });
        assert_eq!(taps.tap(0.9, 2800), Tapped::Jump { back: false, total: 10 });
        assert_eq!(taps.tap(0.1, 3000), Tapped::MaybeTwice);
        assert_eq!(taps.tap(0.1, 3900), Tapped::MaybeTwice);
    }

    #[test]
    fn steps_add_up_until_there_is_a_pause() {
        let mut steps = Steps::default();
        assert_eq!(steps.add(5., 100., 1440., 1000), 105.);
        assert_eq!(steps.add(5., 100., 1440., 1300), 110.);
        assert_eq!(steps.words(), "+10 s · 1:50");
        assert_eq!(steps.add(5., 200., 1440., 9000), 205.);
        assert_eq!(steps.words(), "+5 s · 3:25");
    }

    fn after(presses: &[f64], from: f64) -> Steps {
        let mut steps = Steps::default();
        for (at, by) in presses.iter().enumerate() {
            steps.add(*by, from, 1440., 1000 + at as i64 * 400);
        }
        steps
    }

    #[test]
    fn steps_both_ways_count_into_one_total() {
        let steps = after(&[5., 5., -5., 5., 5.], 100.);
        assert_eq!((steps.count().as_str(), steps.back()), ("+15", false));
        let even = after(&[5., -5.], 100.);
        assert_eq!((even.count().as_str(), even.back()), ("0", true));
        let back = after(&[5., -5., -5.], 100.);
        assert_eq!((back.count().as_str(), back.back()), ("−5", true));
    }

    #[test]
    fn the_total_is_what_was_really_moved_at_the_ends() {
        assert_eq!(after(&[-5., -5.], 3.).count(), "−3");
        assert_eq!(after(&[5., 5.], 1438.).count(), "+2");
        assert_eq!(after(&[-5., 5.], 3.).count(), "+2");
    }

    #[test]
    fn the_volume_steps_from_silence_when_muted() {
        assert_eq!(volume_after(0.8, false, 0.1), 0.9);
        assert_eq!(volume_after(0.8, true, 0.1), 0.1);
        assert_eq!(volume_after(0.02, false, -0.05), 0.);
        assert_eq!(unmuted(0.8, false, None), (0.8, true));
        assert_eq!(unmuted(0.05, true, None), (0.5, false));
        assert_eq!(unmuted(0., false, None), (0.5, false));
        assert_eq!(unmuted(0., true, Some(0.12)), (0.12, false));
        assert_eq!(unmuted(0.12, false, Some(0.12)), (0.12, true));
    }

    #[test]
    fn subtitles_turn_to_the_next_track_and_then_off() {
        let all = [Words::Track(2), Words::Track(5), Words::Own, Words::Jimaku(3)];
        let named = all.map(|words| (words, SharedString::default()));
        let next = |shown| next_words(&named, shown).map(|(words, _)| *words);
        assert_eq!(next(Words::Off), Some(Words::Track(2)));
        assert_eq!(next(Words::Track(2)), Some(Words::Track(5)));
        assert_eq!(next(Words::Track(5)), Some(Words::Own));
        assert_eq!(next(Words::Jimaku(3)), None);
    }

    #[test]
    fn turning_down_while_muted_stays_silent() {
        assert_eq!(turned(0.8, true, -0.1), (0.7, true));
        assert_eq!(turned(0.8, true, 0.1), (0.1, false));
        assert_eq!(turned(0.8, false, -0.1), (0.7, false));
        assert_eq!((volume_words(0.7, true), volume_words(0.7, false)), ("Muted".into(), "Volume 70%".into()));
    }

    #[test]
    fn a_frame_step_is_one_picture_long() {
        assert_eq!(frame_after(10., 100., 4., true), 10.25);
        assert_eq!(frame_after(0.01, 100., 25., false), 0.);
        assert_eq!((frame_after(100., 100., 25., true), frame_after(10., 100., 0., true)), (100., 10.));
    }
}
