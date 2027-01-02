use std::ops::RangeInclusive;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{
    AccessibleAction, App, Context, ElementId, FocusHandle, KeyDownEvent, Role, SharedString, Window, div, relative,
};
use gpui_kit::TestSupportExt as _;

use super::super::{TARGET, ring, tip};
use super::pull::{Pull, Puller};
use super::{Did, kept};
use crate::look::{self, Words, u};

const HANDLE: f32 = 16.;

type Told = Rc<dyn Fn(f32) -> SharedString>;

#[derive(Clone)]
struct Set {
    name: SharedString,
    value: f32,
    low: f32,
    high: f32,
    step: f32,
    words: Option<Told>,
    bare: bool,
    width: Option<f32>,
    over_picture: bool,
    keeps_focus: bool,
    off: Option<SharedString>,
    change: Option<Did<f32>>,
    done: Option<Did<f32>>,
}

#[derive(IntoElement)]
pub struct Slider {
    id: ElementId,
    set: Set,
}

pub fn slider(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    value: f32,
    range: RangeInclusive<f32>,
) -> Slider {
    let (low, high) = range.into_inner();
    Slider {
        id: id.into(),
        set: Set {
            name: name.into(),
            value,
            low,
            high: high.max(low),
            step: 1.,
            words: None,
            bare: false,
            width: None,
            over_picture: false,
            keeps_focus: false,
            off: None,
            change: None,
            done: None,
        },
    }
}

impl Slider {
    fn set(mut self, set: impl FnOnce(&mut Set)) -> Self {
        set(&mut self.set);
        self
    }

    pub fn step(self, step: f32) -> Self {
        self.set(|set| set.step = step)
    }

    pub fn words(self, words: impl Fn(f32) -> SharedString + 'static) -> Self {
        self.set(|set| set.words = Some(Rc::new(words)))
    }

    pub fn bare(self) -> Self {
        self.set(|set| set.bare = true)
    }

    pub fn width(self, width: f32) -> Self {
        self.set(|set| set.width = Some(width))
    }

    pub fn over_picture(self) -> Self {
        self.set(|set| set.over_picture = true)
    }

    pub fn keeps_focus(self) -> Self {
        self.set(|set| set.keeps_focus = true)
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        let why = why.into();
        self.set(|set| set.off = why)
    }

    pub fn on_change(self, change: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.set(|set| set.change = Some(Rc::new(change)))
    }

    pub fn on_done(self, done: impl Fn(f32, &mut Window, &mut App) + 'static) -> Self {
        self.set(|set| set.done = Some(Rc::new(done)))
    }
}

impl RenderOnce for Slider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let set = self.set.clone();
        let line = kept(self.id, window, cx, |_, cx| Line {
            set,
            pulled: None,
            puller: Puller::default(),
            focus: cx.focus_handle().tab_stop(true),
        });
        line.update(cx, |line, _| line.set = self.set);
        line
    }
}

fn on_step(value: f32, set: &Set) -> f32 {
    let steps = if set.step > 0. { ((value - set.low) / set.step).round() * set.step } else { value - set.low };
    (set.low + steps).clamp(set.low, set.high)
}

fn stepped(key: &str, value: f32, set: &Set) -> Option<f32> {
    let one = if set.step > 0. { set.step } else { (set.high - set.low) / 100. };
    let page = ((set.high - set.low) / 10.).max(one);
    let to = match key {
        "right" | "up" => value + one,
        "left" | "down" => value - one,
        "pageup" => value + page,
        "pagedown" => value - page,
        "home" => set.low,
        "end" => set.high,
        _ => return None,
    };
    Some(on_step(to, set))
}

struct Line {
    set: Set,
    pulled: Option<f32>,
    puller: Puller,
    focus: FocusHandle,
}

impl Line {
    fn value(&self) -> f32 {
        self.pulled.unwrap_or(self.set.value).clamp(self.set.low, self.set.high)
    }

    fn words(&self, value: f32) -> SharedString {
        match &self.set.words {
            Some(words) => words(value),
            None => format!("{}", (value * 100.).round() / 100.).into(),
        }
    }

    fn pull(&mut self, pull: Pull, window: &mut Window, cx: &mut Context<Self>) {
        let (part, last) = match pull {
            Pull::Held(part) => (part, false),
            Pull::Done(part) => (part, true),
            Pull::Away => {
                if let Some(to) = self.pulled.take() {
                    self.tell(to, false, true, window, cx);
                }
                return;
            }
            Pull::Over(_) => return,
        };
        let to = on_step(self.set.low + part * (self.set.high - self.set.low), &self.set);
        let moved = to != self.value();
        self.pulled = (!last).then_some(to);
        self.tell(to, moved, last, window, cx);
    }

    fn tell(&mut self, to: f32, moved: bool, last: bool, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let change = self.set.change.clone().filter(|_| moved);
        let done = self.set.done.clone().filter(|_| last);
        window.defer(cx, move |window, cx| {
            for told in [change, done].into_iter().flatten() {
                told(to, window, cx);
            }
        });
    }

    fn press(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(to) = stepped(key, self.value(), &self.set).filter(|_| self.set.off.is_none()) else { return false };
        if to != self.value() {
            self.tell(to, true, true, window, cx);
        }
        true
    }
}

impl Render for Line {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let set = &self.set;
        let value = self.value();
        let part = if set.high > set.low { (value - set.low) / (set.high - set.low) } else { 0. };
        let words = self.words(value);
        let off = set.off.is_some();
        let ground = if set.over_picture && !look.plain { gpui::white().opacity(0.3) } else { look.edge };
        let ring = ring(&look);
        let shown = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let view = cx.entity();
        let area = (!off).then(|| {
            self.puller.area(HANDLE / 2., !set.keeps_focus, move |pull, window, cx| {
                view.update(cx, |line, cx| line.pull(pull, window, cx));
            })
        });
        let (more, less) = (cx.entity(), cx.entity());
        div()
            .flex()
            .items_center()
            .gap(u(12.))
            .map(|all| match set.width {
                Some(width) => all.w(u(width)).flex_none(),
                None => all.w_full(),
            })
            .child(
                div()
                    .id("slider")
                    .role(Role::Slider)
                    .aria_label(set.name.clone())
                    .aria_numeric_value(f64::from(value))
                    .aria_min_numeric_value(f64::from(set.low))
                    .aria_max_numeric_value(f64::from(set.high))
                    .aria_numeric_value_step(f64::from(set.step))
                    .aria_value(words.clone())
                    .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| {
                        more.update(cx, |line, cx| line.press("right", window, cx));
                    })
                    .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| {
                        less.update(cx, |line, cx| line.press("left", window, cx));
                    })
                    .test_support()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|line, event: &KeyDownEvent, window, cx| {
                        if !event.keystroke.modifiers.modified() && line.press(&event.keystroke.key, window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(u(TARGET))
                    .when(off, |all| all.opacity(0.4).aria_disabled(true))
                    .when(!off, |all| all.cursor_pointer())
                    .when_some(set.off.clone().filter(|why| !why.is_empty()), |all, why| all.tooltip(tip(why)))
                    .child(
                        div()
                            .absolute()
                            .left(u(HANDLE / 2.))
                            .right(u(HANDLE / 2.))
                            .top(u((TARGET - 4.) / 2.))
                            .h(u(4.))
                            .rounded_full()
                            .bg(ground)
                            .child(div().h_full().w(relative(part)).rounded_full().bg(look.accent))
                            .child(
                                div()
                                    .absolute()
                                    .top(u((4. - HANDLE) / 2.))
                                    .left(relative(part))
                                    .ml(u(-HANDLE / 2.))
                                    .size(u(HANDLE))
                                    .rounded_full()
                                    .bg(if set.over_picture && !look.plain { gpui::white() } else { look.text })
                                    .when(shown, |handle| handle.shadow(ring)),
                            ),
                    )
                    .children(area),
            )
            .when(!set.bare, |all| {
                all.child(
                    div()
                        .flex_none()
                        .min_w(u(44.))
                        .text_right()
                        .small_words()
                        .whitespace_nowrap()
                        .text_color(look.muted)
                        .child(words),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(low: f32, high: f32, step: f32) -> Set {
        slider("s", "S", low, low..=high).step(step).set
    }

    #[test]
    fn values_stand_on_their_steps_and_inside_the_ends() {
        let volume = set(0., 1., 0.05);
        assert!((on_step(0.52, &volume) - 0.5).abs() < 0.001);
        assert_eq!(on_step(7., &volume), 1.);
        assert_eq!(on_step(-7., &volume), 0.);
        assert_eq!(on_step(2.6, &set(1., 3., 0.)), 2.6);
    }

    #[test]
    fn keys_move_by_one_step_or_a_tenth() {
        let whole = set(0., 100., 5.);
        assert_eq!(stepped("right", 50., &whole), Some(55.));
        assert_eq!(stepped("down", 0., &whole), Some(0.));
        assert_eq!(stepped("pageup", 50., &whole), Some(60.));
        assert_eq!(stepped("end", 50., &whole), Some(100.));
        assert_eq!(stepped("x", 50., &whole), None);
    }
}
