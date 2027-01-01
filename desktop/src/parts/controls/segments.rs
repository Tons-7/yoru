use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, ElementId, KeyDownEvent, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::super::motion::Spot;
use super::super::{TARGET, icon, ring, tip};
use super::{Did, along};
use crate::look::{self, Words, u};

pub const FLOATS: f32 = TARGET + 8.;

struct Part<T> {
    value: T,
    name: SharedString,
    icon: Option<&'static str>,
    only_icon: bool,
}

#[derive(IntoElement)]
pub struct Segments<T: Clone + PartialEq + 'static> {
    id: ElementId,
    name: SharedString,
    value: T,
    parts: Vec<Part<T>>,
    wide: bool,
    light: bool,
    floats: bool,
    off: Option<SharedString>,
    change: Option<Did<T>>,
}

pub fn segments<T: Clone + PartialEq + 'static>(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    value: T,
) -> Segments<T> {
    let (id, name) = (id.into(), name.into());
    Segments { id, name, value, parts: Vec::new(), wide: false, light: false, floats: false, off: None, change: None }
}

impl<T: Clone + PartialEq + 'static> Segments<T> {
    fn add(mut self, part: Part<T>) -> Self {
        self.parts.push(part);
        self
    }

    pub fn part(self, value: T, name: impl Into<SharedString>) -> Self {
        self.add(Part { value, name: name.into(), icon: None, only_icon: false })
    }

    pub fn part_with(self, value: T, icon: &'static str, name: impl Into<SharedString>) -> Self {
        self.add(Part { value, name: name.into(), icon: Some(icon), only_icon: false })
    }

    pub fn icon_part(self, value: T, icon: &'static str, name: impl Into<SharedString>) -> Self {
        self.add(Part { value, name: name.into(), icon: Some(icon), only_icon: true })
    }

    pub fn wide(self) -> Self {
        Self { wide: true, ..self }
    }

    pub fn light(self) -> Self {
        Self { light: true, ..self }
    }

    pub fn floats(self) -> Self {
        Self { floats: true, ..self }
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn on_change(self, change: impl Fn(T, &mut Window, &mut App) + 'static) -> Self {
        Self { change: Some(Rc::new(change)), ..self }
    }
}

impl<T: Clone + PartialEq + 'static> RenderOnce for Segments<T> {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let ring = ring(&look);
        let off = self.off.is_some();
        let at = self.parts.iter().position(|part| part.value == self.value);
        let change = self.change.filter(|_| !off);
        let values: Vec<T> = self.parts.iter().map(|part| part.value.clone()).collect();
        let count = values.len();
        let (light, floats) = (self.light, self.floats);
        let (tall, sides, round) = match (floats, light) {
            (true, _) => (TARGET, 16., TARGET / 2.),
            (_, true) => (30., 12., 15.),
            _ => (34., 14., 8.),
        };
        let (fill, chosen_ink, sign) = match (look.plain, floats) {
            (true, _) => (look.accent, look.on_accent, look.on_accent),
            (_, true) => (look.accent.opacity(0.34), look.text, look.accent_text),
            _ => (look.control, look.control_text, look.control_text),
        };
        let spot = Spot::default();
        let parts: Vec<_> = self
            .parts
            .into_iter()
            .enumerate()
            .map(|(index, part)| {
                let chosen = at == Some(index);
                let ink = match chosen {
                    true => chosen_ink,
                    false if light => look.muted,
                    false => look.body,
                };
                let over = if chosen || look.plain { chosen_ink } else { look.text };
                let press = change.clone().filter(|_| !chosen);
                let value = part.value.clone();
                div()
                    .id(("part", index))
                    .group("part")
                    .role(Role::RadioButton)
                    .aria_label(part.name.clone())
                    .aria_toggled(chosen.into())
                    .aria_position_in_set(index + 1)
                    .aria_size_of_set(count)
                    .when(chosen, |it| it.aria_active_descendant())
                    .h(u(TARGET))
                    .min_w(u(TARGET))
                    .flex()
                    .items_center()
                    .when(self.wide, |it| it.flex_1())
                    .when(press.is_some(), |it| it.cursor_pointer())
                    .when(part.only_icon, |it| it.tooltip(tip(part.name.clone())))
                    .when_some(press, |it, press| it.on_click(move |_, window, cx| press(value.clone(), window, cx)))
                    .child(
                        div()
                            .relative()
                            .h(u(tall))
                            .w_full()
                            .px(u(if part.only_icon { 11. } else { sides }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(u(8.))
                            .rounded(u(round))
                            .whitespace_nowrap()
                            .label_words()
                            .when(chosen, |it| it.child(spot.here()))
                            .text_color(ink)
                            .when(!off, |it| it.group_hover("part", move |it| it.text_color(over)))
                            .children(
                                part.icon
                                    .map(|name| icon(name).size(u(18.)).text_color(if chosen { sign } else { ink })),
                            )
                            .when(!part.only_icon, |it| it.child(part.name)),
                    )
                    .test_support()
            })
            .collect();
        div()
            .id(self.id)
            .role(Role::RadioGroup)
            .aria_label(self.name)
            .tab_index(0)
            .relative()
            .flex_none()
            .h(u(if floats { FLOATS } else { TARGET }))
            .rounded(u(if floats { FLOATS / 2. } else { 12. }))
            .when(floats, |all| {
                let ground = if look.plain { look.page } else { look.float.opacity(0.9) };
                all.px(u(3.)).py(u(3.)).bg(ground).border_1().border_color(look.line).shadow(look.floating())
            })
            .focus_visible(move |all| all.shadow(ring))
            .when(self.wide, |all| all.w_full())
            .when(off, |all| all.opacity(0.4).aria_disabled(true))
            .when_some(self.off.filter(|why| !why.is_empty()), |all, why| all.tooltip(tip(why)))
            .when_some(change, |all, change| {
                all.on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers.modified() {
                        return;
                    }
                    let Some(to) = along(&event.keystroke.key, at, values.len()) else { return };
                    cx.stop_propagation();
                    if Some(to) != at {
                        change(values[to].clone(), window, cx);
                    }
                })
            })
            .when(!light && !floats, |all| {
                all.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(u(2.))
                        .h(u(40.))
                        .rounded(u(10.))
                        .bg(look.card)
                        .border_1()
                        .border_color(look.line),
                )
            })
            .child(
                div()
                    .relative()
                    .when(!light && !floats, |all| all.px(u(3.)))
                    .flex()
                    .child(spot.mark(fill, round))
                    .children(parts),
            )
            .test_support()
    }
}
