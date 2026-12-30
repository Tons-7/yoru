use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, Div, ElementId, KeyDownEvent, Role, SharedString, Stateful, Toggled, Window, div};
use gpui_kit::TestSupportExt as _;

use crate::look::{self, Look, Words, u};
use crate::parts::controls::track;
use crate::parts::motion::{Spot, part_of};
use crate::parts::{TARGET, icon, ring, ring_inside, tip};

pub const EPISODE: &str = "This episode";
pub const SHOW: &str = "This show";
pub const PC: &str = here!(This);

pub type Press = Rc<dyn Fn(&mut Window, &mut App)>;

pub fn press(run: impl Fn(&mut Window, &mut App) + 'static) -> Press {
    Rc::new(run)
}

pub fn heading(title: impl Into<SharedString>, reach: &'static str, look: &Look) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(u(12.))
        .h(u(36.))
        .px(u(12.))
        .child(div().small_words().text_color(look.muted).child(title.into()))
        .child(div().tiny_words().text_color(look.quiet).child(reach))
}

pub fn line(look: &Look) -> Div {
    div().h(gpui::px(1.)).my(u(8.)).mx(u(12.)).bg(look.line)
}

pub fn note(words: impl Into<SharedString>, look: &Look) -> Div {
    div().px(u(12.)).py(u(6.)).small_words().text_color(look.muted).child(words.into())
}

pub fn bad(words: impl Into<SharedString>, look: &Look) -> Div {
    div()
        .flex()
        .items_start()
        .gap(u(8.))
        .px(u(12.))
        .py(u(6.))
        .small_words()
        .text_color(look.bad)
        .child(icon("circle-alert").size(u(16.)).text_color(look.bad))
        .child(div().min_w_0().child(words.into()))
}

fn row(
    id: impl Into<ElementId>,
    name: SharedString,
    role: Role,
    off: Option<SharedString>,
    press: Option<Press>,
    look: &Look,
) -> Stateful<Div> {
    let (over, ring) = (look.control, ring_inside(look));
    let still = off.is_some();
    div()
        .id(id)
        .role(role)
        .aria_label(name)
        .tab_index(0)
        .flex()
        .items_center()
        .gap(u(12.))
        .min_h(u(TARGET))
        .px(u(12.))
        .py(u(6.))
        .rounded(u(8.))
        .focus_visible(move |row| row.shadow(ring))
        .map(|row| match still {
            true => row.aria_disabled(true).opacity(0.5),
            false => row.cursor_pointer().hover(move |row| row.bg(over)),
        })
        .when_some(off.filter(|why| !why.is_empty()), |row, why| row.tooltip(tip(why)))
        .when_some(press.filter(|_| !still), |row, press| {
            row.on_click(move |_, window, cx| {
                cx.stop_propagation();
                press(window, cx);
            })
        })
}

fn words(label: SharedString, under: Option<SharedString>, look: &Look) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().body_words().text_color(look.text).child(label))
        .children(under.map(|under| div().small_words().text_color(look.muted).child(under)))
}

#[derive(IntoElement)]
pub struct Line {
    id: ElementId,
    label: SharedString,
    under: Option<SharedString>,
    off: Option<SharedString>,
    kind: Kind,
    press: Option<Press>,
}

enum Kind {
    Pick(bool),
    Switch(bool),
    Go(SharedString),
    Plain(Option<&'static str>),
    More(bool),
}

fn line_of(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: Kind) -> Line {
    Line { id: id.into(), label: label.into(), under: None, off: None, kind, press: None }
}

pub fn pick(id: impl Into<ElementId>, label: impl Into<SharedString>, chosen: bool) -> Line {
    line_of(id, label, Kind::Pick(chosen))
}

pub fn switch(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Line {
    line_of(id, label, Kind::Switch(on))
}

pub fn go(id: impl Into<ElementId>, label: impl Into<SharedString>, value: impl Into<SharedString>) -> Line {
    line_of(id, label, Kind::Go(value.into()))
}

pub fn plain(id: impl Into<ElementId>, label: impl Into<SharedString>, icon: Option<&'static str>) -> Line {
    line_of(id, label, Kind::Plain(icon))
}

pub fn more(id: impl Into<ElementId>, label: impl Into<SharedString>, open: bool) -> Line {
    line_of(id, label, Kind::More(open))
}

impl Line {
    pub fn under(self, words: impl Into<SharedString>) -> Self {
        let words = words.into();
        Self { under: (!words.is_empty()).then_some(words), ..self }
    }

    pub fn off(self, why: Option<SharedString>) -> Self {
        Self { off: why, ..self }
    }

    pub fn does(self, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { press: Some(press(run)), ..self }
    }
}

impl RenderOnce for Line {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let knob = match self.kind {
            Kind::Switch(on) => Some(track(part_of(&self.id, "knob"), on, window, cx)),
            _ => None,
        };
        let look = look::of(cx);
        let role = match self.kind {
            Kind::Pick(_) => Role::RadioButton,
            Kind::Switch(_) => Role::Switch,
            _ => Role::Button,
        };
        let under = self.off.clone().filter(|why| !why.is_empty()).or(self.under);
        let row = row(self.id, self.label.clone(), role, self.off, self.press, look);
        let toggled = |on: bool| if on { Toggled::True } else { Toggled::False };
        let row = match &self.kind {
            Kind::Pick(on) => {
                let tick = if *on { icon("check") } else { icon("check").opacity(0.) };
                row.aria_toggled(toggled(*on)).child(tick.size(u(18.)).text_color(look.accent_text))
            }
            Kind::Switch(on) => row.aria_toggled(toggled(*on)),
            Kind::More(open) => row.aria_expanded(*open),
            Kind::Plain(Some(name)) => row.child(icon(name).size(u(18.)).text_color(look.body)),
            Kind::Plain(None) | Kind::Go(_) => row,
        };
        let row = row.child(words(self.label, under, look));
        let end: Option<AnyElement> = match self.kind {
            Kind::Switch(_) => knob.map(IntoElement::into_any_element),
            Kind::Go(value) => Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(u(6.))
                    .child(div().small_words().text_color(look.muted).child(value))
                    .child(icon("chevron-right").size(u(16.)).text_color(look.muted))
                    .into_any_element(),
            ),
            Kind::More(open) => {
                let name = if open { "chevron-up" } else { "chevron-down" };
                Some(icon(name).size(u(16.)).text_color(look.muted).into_any_element())
            }
            _ => None,
        };
        row.children(end).test_support()
    }
}

#[derive(IntoElement)]
pub struct Segments {
    id: SharedString,
    label: SharedString,
    under: Option<SharedString>,
    options: Vec<(SharedString, SharedString)>,
    chosen: SharedString,
    off: Option<SharedString>,
    bare: bool,
    choose: Rc<dyn Fn(&str, &mut Window, &mut App)>,
}

pub fn segments<A: Into<SharedString>, B: Into<SharedString>>(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    options: impl IntoIterator<Item = (A, B)>,
    chosen: impl Into<SharedString>,
    choose: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> Segments {
    Segments {
        id: id.into(),
        label: label.into(),
        under: None,
        options: options.into_iter().map(|(value, label)| (value.into(), label.into())).collect(),
        chosen: chosen.into(),
        off: None,
        bare: false,
        choose: Rc::new(choose),
    }
}

impl Segments {
    pub fn under(self, words: impl Into<SharedString>) -> Self {
        let words = words.into();
        Self { under: (!words.is_empty()).then_some(words), ..self }
    }

    pub fn off(self, why: Option<SharedString>) -> Self {
        Self { off: why, ..self }
    }

    pub fn bare(self) -> Self {
        Self { bare: true, ..self }
    }
}

fn beside(key: &str, at: Option<usize>, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match key {
        "right" | "down" => Some(at.map_or(0, |at| if at >= last { 0 } else { at + 1 })),
        "left" | "up" => Some(at.map_or(last, |at| if at == 0 { last } else { at - 1 })),
        _ => None,
    }
}

impl RenderOnce for Segments {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let spot = Spot::default();
        let look = look::of(cx);
        let still = self.off.is_some();
        let under = self.off.clone().filter(|why| !why.is_empty()).or(self.under);
        let values: Vec<_> = self.options.iter().map(|(value, _)| value.clone()).collect();
        let at = values.iter().position(|value| *value == self.chosen);
        let ring = if self.bare { ring(look) } else { ring_inside(look) };
        let turn = self.choose.clone();
        let mark = spot.mark(look.control, 8.);
        let parts = self.options.into_iter().map(|(value, words)| {
            let on = value == self.chosen;
            let choose = self.choose.clone();
            let (over, name) = (look.control_hover, SharedString::from(format!("{}: {words}", self.label)));
            div()
                .id(SharedString::from(format!("{}-{value}", self.id)))
                .role(Role::RadioButton)
                .aria_label(name)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .h(u(TARGET))
                .px(u(6.))
                .rounded(u(8.))
                .label_words()
                .whitespace_nowrap()
                .text_color(if on { look.control_text } else { look.body })
                .relative()
                .when(on, |part| part.child(spot.here()))
                .map(|part| match still {
                    true => part.aria_disabled(true),
                    false => part.cursor_pointer().when(!on, |part| part.hover(move |part| part.bg(over))).on_click(
                        move |_, window, cx| {
                            cx.stop_propagation();
                            choose(&value, window, cx);
                        },
                    ),
                })
                .child(words)
                .test_support()
        });
        let strip = div()
            .flex()
            .gap(u(2.))
            .p(u(2.))
            .rounded(u(10.))
            .bg(look.card)
            .border_1()
            .border_color(look.line)
            .relative()
            .child(mark)
            .children(parts);
        div()
            .id(self.id.clone())
            .role(Role::RadioGroup)
            .aria_label(self.label.clone())
            .rounded(u(10.))
            .when(!still, |all| {
                all.tab_index(0).focus_visible(move |all| all.shadow(ring)).on_key_down(
                    move |event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers.modified() {
                            return;
                        }
                        let Some(to) = beside(&event.keystroke.key, at, values.len()) else { return };
                        cx.stop_propagation();
                        turn(&values[to], window, cx);
                    },
                )
            })
            .flex()
            .flex_col()
            .when(!self.bare, |all| all.px(u(12.)).py(u(6.)).gap(u(6.)))
            .when(still, |all| all.opacity(0.5))
            .when_some(self.off.filter(|why| !why.is_empty()), |all, why| all.tooltip(tip(why)))
            .when(!self.bare, |all| all.child(words(self.label, under, look)))
            .child(strip)
            .test_support()
    }
}

pub fn clock(seconds: f64) -> String {
    let all = if seconds.is_finite() { seconds.max(0.).round() as u64 } else { 0 };
    let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
    if hours > 0 { format!("{hours}:{minutes:02}:{seconds:02}") } else { format!("{minutes}:{seconds:02}") }
}
