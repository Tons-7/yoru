use std::rc::Rc;

use gpui::prelude::*;
use gpui::{App, ElementId, KeyDownEvent, Role, SharedString, Window, div, transparent_black};
use gpui_kit::TestSupportExt as _;

use super::super::{TARGET, icon, ring, ring_inside, tip};
use super::choices::{self, Choice, Seat, State, Told};
use super::{Did, kept};
use crate::look::{self, Look, Words, u};

const FACE: f32 = 36.;

#[derive(IntoElement)]
pub struct Pill {
    id: ElementId,
    pub(super) told: Told,
    icon: Option<&'static str>,
    unset: Option<SharedString>,
    off: Option<SharedString>,
}

pub fn pill(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Pill {
    let title = title.into();
    let mut told = Told::new(title.clone());
    told.clears = true;
    told.search_words = format!("Filter {}…", title.to_lowercase()).into();
    Pill { id: id.into(), told, icon: None, unset: None, off: None }
}

impl Pill {
    fn told(mut self, set: impl FnOnce(&mut Told)) -> Self {
        set(&mut self.told);
        self
    }

    pub fn icon(self, icon: &'static str) -> Self {
        Self { icon: Some(icon), ..self }
    }

    pub fn unset(self, words: impl Into<SharedString>) -> Self {
        Self { unset: Some(words.into()), ..self }
    }

    pub fn many(self) -> Self {
        self.told(|told| told.many = true)
    }

    pub fn choices(self, items: impl Into<Rc<[Choice]>>) -> Self {
        self.told(|told| told.items = items.into())
    }

    pub fn popular(self, values: impl Into<Rc<[SharedString]>>) -> Self {
        self.told(|told| told.popular = values.into())
    }

    pub fn picked(self, picked: impl IntoIterator<Item = impl Into<SharedString>>) -> Self {
        self.told(|told| told.picked = picked.into_iter().map(Into::into).collect())
    }

    pub fn say(self, words: impl Into<SharedString>) -> Self {
        self.told(|told| told.state = State::Say(words.into()))
    }

    pub fn failed(self, words: impl Into<SharedString>, retry: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.told(|told| told.state = State::Failed(words.into(), Rc::new(retry)))
    }

    pub fn nothing(self, words: impl Into<SharedString>) -> Self {
        self.told(|told| told.nothing = words.into())
    }

    pub fn search_words(self, words: impl Into<SharedString>) -> Self {
        self.told(|told| told.search_words = words.into())
    }

    pub fn on_typed(self, typed: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.told(|told| told.typed = Some(Rc::new(typed)))
    }

    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn on_change(self, change: impl Fn(Vec<SharedString>, &mut Window, &mut App) + 'static) -> Self {
        self.told(|told| told.change = Some(Rc::new(change)))
    }
}

fn written(title: &str, picked: &[SharedString]) -> String {
    match picked {
        [] => title.to_string(),
        [first, rest @ ..] if rest.len() >= 2 => format!("{first} +{}", rest.len()),
        some => format!("{title}: {}", some.join(", ")),
    }
}

struct Face {
    fill: gpui::Hsla,
    over: gpui::Hsla,
    ink: gpui::Hsla,
}

fn face(set: bool, open: bool, look: &Look) -> Face {
    if look.plain {
        let (fill, ink) = if set { (look.accent, look.on_accent) } else { (look.control, look.control_text) };
        return Face { fill, over: fill, ink };
    }
    if set {
        return Face { fill: look.tint_strong, over: look.accent.opacity(0.28), ink: look.accent_text };
    }
    Face {
        fill: if open { look.control_hover } else { look.control },
        over: look.control_hover,
        ink: look.control_text,
    }
}

impl RenderOnce for Pill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let seat = kept(self.id.clone(), window, cx, |_, _| Seat::default());
        choices::refresh(&seat, &self.told, window, cx);
        let open = seat.read(cx).is_open();
        let measure = seat.read(cx).measure();
        let off = self.off.is_some();
        let set = !self.told.picked.is_empty();
        let labels: Vec<_> = self.told.picked.iter().map(|value| self.told.label_of(value)).collect();
        let words = SharedString::from(written(&self.told.title, &labels));
        let spoken = if set { format!("{}: {}", self.told.title, labels.join(", ")).into() } else { words.clone() };
        let words = self.unset.filter(|_| !set).unwrap_or(words);
        let Face { fill, over, ink } = face(set, open, &look);
        let ring_main = if set { ring_inside(&look) } else { ring(&look) };
        let ring_clear = ring_inside(&look);
        let title = self.told.title.clone();
        let change = self.told.change.clone();
        let show = {
            let (seat, told) = (seat.clone(), self.told);
            move |window: &mut Window, cx: &mut App| choices::open(&seat, told.clone(), 0., window, cx)
        };
        let by_key = show.clone();
        let main = self.id.clone();
        div()
            .id(self.id)
            .group("pill")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .max_w_full()
            .h(u(TARGET))
            .when(off, |all| all.opacity(0.4))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(u((TARGET - FACE) / 2.))
                    .h(u(FACE))
                    .rounded_full()
                    .bg(fill)
                    .when(look.outline > 0., |it| it.border_1().border_color(look.text))
                    .when(!off, |it| it.group_hover("pill", move |it| it.bg(over))),
            )
            .child(measure)
            .child(
                div()
                    .id(main)
                    .role(Role::ComboBox)
                    .aria_label(spoken)
                    .aria_expanded(open)
                    .tab_index(0)
                    .relative()
                    .h_full()
                    .min_w(u(TARGET))
                    .min_w_0()
                    .pl(u(14.))
                    .pr(u(if set { 8. } else { 12. }))
                    .flex()
                    .items_center()
                    .gap(u(6.))
                    .rounded_full()
                    .focus_visible(move |it| it.shadow(ring_main))
                    .label_words()
                    .text_color(ink)
                    .when(off, |it| it.aria_disabled(true))
                    .when_some(self.off.filter(|why| !why.is_empty()), |it, why| it.tooltip(tip(why)))
                    .when(!off, |it| {
                        it.cursor_pointer()
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                show(window, cx);
                            })
                            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                                if event.keystroke.key == "down" && !event.keystroke.modifiers.modified() {
                                    cx.stop_propagation();
                                    by_key(window, cx);
                                }
                            })
                    })
                    .children(self.icon.map(|name| icon(name).size(u(16.)).text_color(ink)))
                    .child(div().min_w_0().max_w(u(280.)).truncate().child(words))
                    .when(!set, |it| it.child(icon("chevron-down").size(u(16.)).text_color(ink)))
                    .test_support(),
            )
            .when_some(change.filter(|_| set && !off), |all, change| {
                all.child(
                    div()
                        .id("clear")
                        .role(Role::Button)
                        .aria_label(SharedString::from(format!("Clear {}", title.to_lowercase())))
                        .tab_index(0)
                        .relative()
                        .flex_none()
                        .size(u(TARGET))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .focus_visible(move |it| it.shadow(ring_clear))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            change(Vec::new(), window, cx);
                        })
                        .child(icon("x").size(u(16.)).text_color(ink))
                        .test_support(),
                )
            })
    }
}

#[derive(IntoElement)]
pub struct TogglePill {
    id: ElementId,
    words: SharedString,
    on: bool,
    off: Option<SharedString>,
    change: Option<Did<bool>>,
}

pub fn toggle_pill(id: impl Into<ElementId>, words: impl Into<SharedString>, on: bool) -> TogglePill {
    TogglePill { id: id.into(), words: words.into(), on, off: None, change: None }
}

impl TogglePill {
    pub fn off(self, why: impl Into<Option<SharedString>>) -> Self {
        Self { off: why.into(), ..self }
    }

    pub fn on_change(self, change: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        Self { change: Some(Rc::new(change)), ..self }
    }
}

impl RenderOnce for TogglePill {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look::of(cx).clone();
        let ring = ring(&look);
        let off = self.off.is_some();
        let next = !self.on;
        let empty = Face { fill: transparent_black(), over: look.hover_row, ink: look.body };
        let Face { fill, over, ink } = if self.on { face(true, false, &look) } else { empty };
        let edge = match (look.outline > 0., self.on) {
            (true, _) => look.text,
            (false, true) => transparent_black(),
            (false, false) => look.edge,
        };
        div()
            .id(self.id)
            .group("pill")
            .role(Role::Button)
            .aria_label(self.words.clone())
            .aria_toggled(self.on.into())
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .h(u(TARGET))
            .min_w(u(TARGET))
            .rounded_full()
            .focus_visible(move |all| all.shadow(ring))
            .when(off, |all| all.opacity(0.4).aria_disabled(true))
            .when(!off, |all| all.cursor_pointer())
            .when_some(self.off.filter(|why| !why.is_empty()), |all, why| all.tooltip(tip(why)))
            .when_some(self.change.filter(|_| !off), |all, change| {
                all.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    change(next, window, cx);
                })
            })
            .child(
                div()
                    .h(u(FACE))
                    .px(u(if self.on { 8.5 } else { 17. }))
                    .flex()
                    .items_center()
                    .gap(u(3.))
                    .rounded_full()
                    .bg(fill)
                    .border_1()
                    .border_color(edge)
                    .label_words()
                    .whitespace_nowrap()
                    .text_color(ink)
                    .when(!off, |it| it.group_hover("pill", move |it| it.bg(over)))
                    .when(self.on, |it| it.child(icon("check").flex_none().size(u(14.)).text_color(ink)))
                    .child(self.words),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pill_says_two_values_and_counts_from_three() {
        let picked = |names: &[&'static str]| names.iter().map(|name| SharedString::from(*name)).collect::<Vec<_>>();
        assert_eq!(written("Genre", &[]), "Genre");
        assert_eq!(written("Genre", &picked(&["Action"])), "Genre: Action");
        assert_eq!(written("Genre", &picked(&["Action", "Drama"])), "Genre: Action, Drama");
        assert_eq!(written("Genre", &picked(&["Action", "Drama", "Magic"])), "Action +2");
    }
}
