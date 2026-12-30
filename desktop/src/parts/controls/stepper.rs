use std::ops::RangeInclusive;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AccessibleAction, App, Context, ElementId, Entity, Role, SharedString, Subscription, Window, div};
use gpui_kit::TestSupportExt as _;
use gpui_kit::component::input::{InputEvent, InputState};

use super::super::button::icon_button;
use super::field::field;
use super::{Did, kept};
use crate::look::{self, Words, u};

#[derive(Clone)]
struct Set {
    name: SharedString,
    less: SharedString,
    more: SharedString,
    value: i64,
    low: i64,
    high: i64,
    step: i64,
    words: SharedString,
    off: Option<SharedString>,
    change: Option<Did<i64>>,
}

#[derive(IntoElement)]
pub struct Stepper {
    id: ElementId,
    set: Set,
}

pub fn stepper(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    value: i64,
    range: RangeInclusive<i64>,
) -> Stepper {
    let (low, high) = range.into_inner();
    Stepper {
        id: id.into(),
        set: Set {
            name: name.into(),
            less: "One less".into(),
            more: "One more".into(),
            value,
            low,
            high: high.max(low),
            step: 1,
            words: SharedString::default(),
            off: None,
            change: None,
        },
    }
}

impl Stepper {
    fn set(mut self, set: impl FnOnce(&mut Set)) -> Self {
        set(&mut self.set);
        self
    }

    pub fn step(self, step: i64) -> Self {
        self.set(|set| set.step = step.max(1))
    }

    pub fn words(self, words: impl Into<SharedString>) -> Self {
        self.set(|set| set.words = words.into())
    }

    pub fn names(self, less: impl Into<SharedString>, more: impl Into<SharedString>) -> Self {
        self.set(|set| (set.less, set.more) = (less.into(), more.into()))
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        let why = why.into();
        self.set(|set| set.off = why)
    }

    pub fn on_change(self, change: impl Fn(i64, &mut Window, &mut App) + 'static) -> Self {
        self.set(|set| set.change = Some(Rc::new(change)))
    }
}

impl RenderOnce for Stepper {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let set = self.set.clone();
        let count = kept(self.id, window, cx, |window, cx| Count::new(set, window, cx));
        let stale = count.update(cx, |count, _| {
            count.set = self.set;
            count.written != count.set.value
        });
        if stale {
            let count = count.clone();
            window.defer(cx, move |window, cx| count.update(cx, |count, cx| count.write(window, cx)));
        }
        count
    }
}

fn typed_number(typed: &str) -> Option<i64> {
    let digits: String = typed.chars().filter(char::is_ascii_digit).take(9).collect();
    let number: i64 = digits.parse().ok()?;
    Some(if typed.trim_start().starts_with('-') { -number } else { number })
}

struct Count {
    set: Set,
    written: i64,
    input: Entity<InputState>,
    _typing: Subscription,
}

impl Count {
    fn new(set: Set, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let written = set.value;
        let input = cx.new(|cx| InputState::new(window, cx).default_value(written.to_string()));
        let typing = cx.subscribe_in(&input, window, |count, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => count.take_typed(window, cx),
            InputEvent::Focus | InputEvent::Change => {}
        });
        Self { set, written, input, _typing: typing }
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.written = self.set.value;
        let words = self.written.to_string();
        self.input.update(cx, |input, cx| {
            if input.value() != words {
                input.set_value(words, window, cx);
            }
        });
        cx.notify();
    }

    fn take_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.input.read(cx).value();
        match typed_number(&typed) {
            Some(number) if number != self.set.value => self.go(number, window, cx),
            _ => self.write(window, cx),
        }
    }

    fn go(&mut self, to: i64, window: &mut Window, cx: &mut Context<Self>) {
        let to = to.clamp(self.set.low, self.set.high);
        let moved = to != self.set.value;
        self.set.value = to;
        self.write(window, cx);
        if let Some(change) = self.set.change.clone().filter(|_| moved) {
            window.defer(cx, move |window, cx| change(to, window, cx));
        }
    }

    fn step(&mut self, way: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.set.off.is_none() {
            let now = typed_number(&self.input.read(cx).value()).unwrap_or(self.set.value);
            self.go(now.saturating_add(way * self.set.step), window, cx);
        }
    }
}

impl Render for Count {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let set = self.set.clone();
        let end = |at_end: bool| set.off.clone().or_else(|| at_end.then(SharedString::default));
        let (more, less) = (cx.entity(), cx.entity());
        let sign = |id: &'static str, name: &SharedString, sign: &'static str, off: Option<SharedString>, way: i64| {
            icon_button(id, sign, name.clone())
                .usual()
                .off(off)
                .on_click(cx.listener(move |count, _, window, cx| count.step(way, window, cx)))
        };
        div()
            .id("stepper")
            .role(Role::SpinButton)
            .aria_label(set.name.clone())
            .aria_numeric_value(set.value as f64)
            .aria_min_numeric_value(set.low as f64)
            .aria_max_numeric_value(set.high as f64)
            .aria_numeric_value_step(set.step as f64)
            .on_a11y_action(AccessibleAction::Increment, move |_, window, cx| {
                more.update(cx, |count, cx| count.step(1, window, cx));
            })
            .on_a11y_action(AccessibleAction::Decrement, move |_, window, cx| {
                less.update(cx, |count, cx| count.step(-1, window, cx));
            })
            .capture_action(cx.listener(|count, _: &gpui_kit::base::input::MoveUp, window, cx| {
                cx.stop_propagation();
                count.step(1, window, cx);
            }))
            .capture_action(cx.listener(|count, _: &gpui_kit::base::input::MoveDown, window, cx| {
                cx.stop_propagation();
                count.step(-1, window, cx);
            }))
            .flex()
            .flex_none()
            .items_center()
            .gap(u(8.))
            .child(sign("less", &set.less, "minus", end(set.value <= set.low), -1))
            .child(field("number", &self.input, set.name.clone()).width(72.).centred().off(set.off.clone()))
            .child(sign("more", &set.more, "plus", end(set.value >= set.high), 1))
            .when(!set.words.is_empty(), |all| {
                all.child(div().body_words().text_color(look.muted).child(set.words.clone()))
            })
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_number_is_read_even_when_untidy() {
        assert_eq!(typed_number(" 12 "), Some(12));
        assert_eq!(typed_number("ep 7"), Some(7));
        assert_eq!(typed_number("-3"), Some(-3));
        assert_eq!(typed_number(""), None);
        assert_eq!(typed_number("99999999999999999999999"), Some(999_999_999));
    }
}
