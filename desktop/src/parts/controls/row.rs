use std::rc::Rc;

use gpui::prelude::*;
use gpui::{AnyElement, App, ElementId, Role, SharedString, Window, div};
use gpui_kit::TestSupportExt as _;

use super::super::settle::{folds, under};
use super::super::{Space, TARGET, icon, ring_inside};
use super::Did;
use super::switch::track;
use crate::look::{self, Words, u};

type Press = Rc<dyn Fn(&mut Window, &mut App)>;

enum Act {
    Nothing,
    Switch(bool, Option<Did<bool>>),
    Open(Press),
    Fold(bool, Press),
}

#[derive(IntoElement)]
pub struct SettingRow {
    id: ElementId,
    name: SharedString,
    help: SharedString,
    this_pc: bool,
    new: bool,
    busy: bool,
    act: Act,
    control: Option<AnyElement>,
    below: Vec<AnyElement>,
    drawer: Option<AnyElement>,
    error: Option<SharedString>,
    off: Option<SharedString>,
    changed: Option<(SharedString, AnyElement)>,
    under: bool,
    first: bool,
    last: bool,
}

pub fn setting_row(id: impl Into<ElementId>, name: impl Into<SharedString>) -> SettingRow {
    SettingRow {
        id: id.into(),
        name: name.into(),
        help: SharedString::default(),
        this_pc: false,
        new: false,
        busy: false,
        act: Act::Nothing,
        control: None,
        below: Vec::new(),
        drawer: None,
        error: None,
        off: None,
        changed: None,
        under: false,
        first: true,
        last: true,
    }
}

impl SettingRow {
    pub fn help(self, help: impl Into<SharedString>) -> Self {
        Self { help: help.into(), ..self }
    }

    pub fn this_pc(self, this_pc: bool) -> Self {
        Self { this_pc, ..self }
    }

    pub fn under(self, under: bool) -> Self {
        Self { under, ..self }
    }

    pub fn new_since_update(self, new: bool) -> Self {
        Self { new, ..self }
    }

    pub fn busy(self, busy: bool) -> Self {
        Self { busy, ..self }
    }

    pub fn switch(self, on: bool, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        Self { act: Act::Switch(on, Some(Rc::new(change))), ..self }
    }

    pub fn opens(self, open: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { act: Act::Open(Rc::new(open)), ..self }
    }

    pub fn folds(self, open: bool, turn: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { act: Act::Fold(open, Rc::new(turn)), ..self }
    }

    pub fn control(self, control: impl IntoElement) -> Self {
        Self { control: Some(control.into_any_element()), ..self }
    }

    pub fn below(mut self, below: impl IntoElement) -> Self {
        self.below.push(div().w_full().pt(u(8.)).child(below).into_any_element());
        self
    }

    pub fn beneath(mut self, beneath: impl IntoElement) -> Self {
        self.below.push(beneath.into_any_element());
        self
    }

    pub fn drawer(self, drawer: impl IntoElement) -> Self {
        Self { drawer: Some(drawer.into_any_element()), ..self }
    }

    pub fn error(self, error: impl Into<Option<SharedString>>) -> Self {
        Self { error: error.into().filter(|words| !words.is_empty()), ..self }
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn changed(self, usual: impl Into<SharedString>, reset: impl IntoElement) -> Self {
        Self { changed: Some((usual.into(), reset.into_any_element())), ..self }
    }
}

impl RenderOnce for SettingRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let still = self.off.is_some() || self.busy;
        let ring = ring_inside(&look);
        let over = look.hover_row;
        let (role, toggled) = match &self.act {
            Act::Nothing => (Role::Group, None),
            Act::Switch(on, _) => (Role::Switch, Some(*on)),
            Act::Open(_) | Act::Fold(..) => (Role::Button, None),
        };
        let unfolded = if let Act::Fold(open, _) = &self.act { Some(*open) } else { None };
        let sign = |name| Some(icon(name).size(u(18.)).text_color(look.muted).into_any_element());
        let shown = match &self.act {
            Act::Switch(on, _) => Some(track((self.id.clone(), "track"), *on, window, cx).into_any_element()),
            Act::Open(_) => sign("chevron-right"),
            Act::Fold(open, _) => sign(if *open { "chevron-up" } else { "chevron-down" }),
            Act::Nothing => None,
        };
        let press: Option<Press> = match self.act {
            Act::Nothing => None,
            Act::Switch(on, change) => {
                change.map(|change| Rc::new(move |window: &mut Window, cx: &mut App| change(!on, window, cx)) as Press)
            }
            Act::Open(press) | Act::Fold(_, press) => Some(press),
        };
        let acts = press.is_some();
        let press = press.filter(|_| !still);
        let ink = if self.off.is_some() { look.muted } else { look.text };
        let line = |words: SharedString| div().small_words().text_color(look.muted).child(words);
        let labelled = self.this_pc && !self.name.ends_with(here!());
        let described = [self.help.clone(), self.off.clone().unwrap_or_default()];
        let described = described.iter().filter(|words| !words.is_empty()).map(|words| words.as_str());
        let described = described.collect::<Vec<_>>().join(" ");
        let (usual, reset) = self.changed.unzip();
        let usual = usual.filter(|usual| !usual.is_empty());
        let words = div()
            .flex_1()
            .min_w(u(if self.help.is_empty() { 120. } else { 200. }))
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(u(8.))
                    .child(div().min_w_0().label_words().text_color(ink).child(self.name.clone()))
                    .when(self.new, |all| all.child(div().size(u(8.)).rounded_full().bg(look.accent)))
                    .when(labelled, |all| all.child(div().tiny_words().text_color(look.quiet).child(here!(This)))),
            )
            .when(!self.help.is_empty(), |all| all.child(line(self.help.clone()).pt(u(2.))))
            .child(folds("usual-slot", 2., usual.map(|usual| line(format!("Default: {usual}").into()))))
            .child(under("off-slot", 2., self.off.filter(|why| !why.is_empty()).map(line)))
            .child(under(
                "error-slot",
                2.,
                self.error.map(|error| {
                    div()
                        .id("error")
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .small_words()
                        .text_color(look.bad)
                        .child(error)
                        .test_support()
                }),
            ));
        let apart = Space::of(window).narrow() && shown.is_some();
        let (control, under_words) = if apart { (None, self.control) } else { (self.control, None) };
        let words = words.when(apart, |words| words.min_w(u(120.)));
        let side = div()
            .flex()
            .flex_none()
            .max_w_full()
            .items_center()
            .justify_end()
            .gap(u(12.))
            .when(still, |all| all.opacity(0.4))
            .children(control)
            .children(shown);
        let side = match reset {
            Some(reset) => {
                div().flex().flex_none().max_w_full().items_center().gap(u(4.)).mr(u(-8.)).child(side).child(reset)
            }
            None => side,
        };
        let whole = div()
            .id(self.id)
            .role(role)
            .aria_label(self.name)
            .when(!described.is_empty(), |all| all.aria_description(described))
            .when_some(toggled, |all, on| all.aria_toggled(on.into()))
            .when_some(unfolded, |all, open| all.aria_expanded(open))
            .w_full()
            .min_h(u(56.))
            .px(u(16.))
            .py(u(if Space::of(window).narrow() { 10. } else { 6. }))
            .flex()
            .flex_col()
            .justify_center()
            .when(self.first, |all| all.rounded_t(u(12.)))
            .when(self.last, |all| all.rounded_b(u(12.)))
            .when(!self.first && !self.under, |all| all.border_t_1().border_color(look.line))
            .child(
                div()
                    .min_h(u(TARGET))
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(u(16.))
                    .child(words.py(u(2.)))
                    .child(side.py(u(2.))),
            )
            .children(
                under_words.map(|control| div().w_full().flex().when(still, |all| all.opacity(0.4)).child(control)),
            )
            .children(self.below);
        let whole = whole
            .when(acts, |all| all.tab_index(0).focus_visible(move |all| all.shadow(ring)))
            .when(acts && still, |all| all.aria_disabled(true))
            .when_some(press, |all, press| {
                all.cursor_pointer().hover(move |all| all.bg(over)).on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    press(window, cx);
                })
            })
            .test_support();
        match self.drawer {
            Some(drawer) => {
                div().w_full().child(whole).child(div().w_full().px(u(16.)).child(drawer)).into_any_element()
            }
            None => whole.into_any_element(),
        }
    }
}

#[derive(IntoElement)]
pub struct SettingGroup {
    title: SharedString,
    about: SharedString,
    rows: Vec<SettingRow>,
}

pub fn setting_group(title: impl Into<SharedString>) -> SettingGroup {
    SettingGroup { title: title.into(), about: SharedString::default(), rows: Vec::new() }
}

impl SettingGroup {
    pub fn about(self, about: impl Into<SharedString>) -> Self {
        Self { about: about.into(), ..self }
    }

    pub fn row(mut self, row: SettingRow) -> Self {
        self.rows.push(row);
        self
    }

    pub fn rows(mut self, rows: impl IntoIterator<Item = SettingRow>) -> Self {
        self.rows.extend(rows);
        self
    }
}

impl RenderOnce for SettingGroup {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx);
        let last = self.rows.len().saturating_sub(1);
        let first = self.rows.first().map(|row| format!("with {}", row.name)).unwrap_or_default().into();
        let rows = self.rows.into_iter().enumerate().map(move |(at, row)| SettingRow {
            first: at == 0,
            last: at == last,
            ..row
        });
        div()
            .id(ElementId::Name(if self.title.is_empty() { first } else { self.title.clone() }))
            .role(Role::Group)
            .aria_label(self.title.clone())
            .w_full()
            .flex()
            .flex_col()
            .when(!self.title.is_empty(), |all| {
                all.child(div().strong_words().text_color(look.text).child(self.title.clone()))
            })
            .when(!self.about.is_empty(), |all| {
                all.child(div().pt(u(2.)).small_words().text_color(look.muted).child(self.about.clone()))
            })
            .child(
                div()
                    .when(!self.title.is_empty(), |all| all.mt(u(8.)))
                    .w_full()
                    .flex()
                    .flex_col()
                    .rounded(u(12.))
                    .bg(look.card)
                    .when(look.outline > 0., |all| all.border_1().border_color(look.line))
                    .children(rows),
            )
    }
}
