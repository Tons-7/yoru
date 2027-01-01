use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    AnyElement, App, Axis, Bounds, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent, Pixels, Role,
    ScrollStrategy, SharedString, Stateful, Subscription, Task, UniformListScrollHandle, WeakEntity, Window, canvas,
    div, uniform_list,
};
use gpui_kit::TestSupportExt as _;
use gpui_kit::base::input::{MoveDown, MoveLeft, MoveRight, MoveUp};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::Scrollbar;

use super::super::button::button;
use super::super::glide::Glide;
use super::super::layers::{self, At};
use super::super::{TARGET, icon};
use super::Did;
use super::field::field;
use crate::look::{self, Words, u};
use crate::rules::options;

const SEARCH_FROM: usize = 13;
const NARROW: f32 = 260.;
const WIDE: f32 = 432.;
const TALLEST: f32 = 374.;
const NOTED: f32 = 56.;
const AROUND: f32 = 6.;
const TYPING: Duration = Duration::from_millis(250);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub value: SharedString,
    pub label: SharedString,
    pub note: SharedString,
}

impl Choice {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { value: value.into(), label: label.into(), note: SharedString::default() }
    }

    pub fn note(self, note: impl Into<SharedString>) -> Self {
        Self { note: note.into(), ..self }
    }

    pub fn same(words: impl Into<SharedString>) -> Self {
        let words = words.into();
        Self::new(words.clone(), words)
    }
}

impl From<options::Choice> for Choice {
    fn from(choice: options::Choice) -> Self {
        Self::new(choice.value, choice.label)
    }
}

#[derive(Clone, Default)]
pub(super) enum State {
    #[default]
    Ready,
    Say(SharedString),
    Failed(SharedString, Rc<dyn Fn(&mut Window, &mut App)>),
}

impl State {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Ready, Self::Ready) => true,
            (Self::Say(one), Self::Say(two)) | (Self::Failed(one, _), Self::Failed(two, _)) => one == two,
            _ => false,
        }
    }
}

#[derive(Clone)]
pub(super) struct Told {
    pub title: SharedString,
    pub items: Rc<[Choice]>,
    pub popular: Rc<[SharedString]>,
    pub picked: Vec<SharedString>,
    pub many: bool,
    pub clears: bool,
    pub state: State,
    pub search_words: SharedString,
    pub nothing: SharedString,
    pub typed: Option<Did<SharedString>>,
    pub change: Option<Did<Vec<SharedString>>>,
}

impl Told {
    pub fn new(title: SharedString) -> Self {
        Self {
            title,
            items: Rc::from([]),
            popular: Rc::from([]),
            picked: Vec::new(),
            many: false,
            clears: false,
            state: State::Ready,
            search_words: SharedString::default(),
            nothing: SharedString::default(),
            typed: None,
            change: None,
        }
    }

    fn same(&self, other: &Self) -> bool {
        self.picked == other.picked
            && self.state.same(&other.state)
            && self.nothing == other.nothing
            && (Rc::ptr_eq(&self.items, &other.items) || self.items == other.items)
            && self.popular == other.popular
    }

    fn searches(&self) -> bool {
        self.typed.is_some() || self.items.len() >= SEARCH_FROM
    }

    pub fn label_of(&self, value: &SharedString) -> SharedString {
        self.items.iter().find(|item| item.value == *value).map_or_else(|| value.clone(), |item| item.label.clone())
    }
}

fn columns_for(told: &Told, wide: bool) -> usize {
    if wide && told.many && told.items.len() >= SEARCH_FROM { 2 } else { 1 }
}

#[derive(Clone, Debug, PartialEq)]
enum Line {
    Head(SharedString),
    Items(Vec<usize>),
}

fn paired(items: Vec<usize>, columns: usize) -> impl Iterator<Item = Line> {
    let rows: Vec<Line> = items.chunks(columns.max(1)).map(|row| Line::Items(row.to_vec())).collect();
    rows.into_iter()
}

fn lines(items: &[Choice], popular: &[SharedString], title: &str, words: &str, columns: usize) -> Vec<Line> {
    let words = words.trim().to_lowercase();
    if !words.is_empty() {
        let fits = |at: &usize| items[*at].label.to_lowercase().contains(&words);
        return paired((0..items.len()).filter(fits).collect(), columns).collect();
    }
    let place = |value: &SharedString| items.iter().position(|item| item.value == *value);
    let first: Vec<usize> = popular.iter().filter_map(place).collect();
    let rest: Vec<usize> = (0..items.len()).filter(|at| !first.contains(at)).collect();
    if first.is_empty() {
        return paired(rest, columns).collect();
    }
    let head = |words: String| Some(Line::Head(words.into())).into_iter();
    head("Popular".into())
        .chain(paired(first, columns))
        .chain(head(format!("All {}", title.to_lowercase())))
        .chain(paired(rest, columns))
        .collect()
}

fn found(lines: &[Line], item: usize) -> Option<(usize, usize)> {
    lines.iter().enumerate().find_map(|(row, line)| match line {
        Line::Items(items) => Some((row, items.iter().position(|at| *at == item)?)),
        Line::Head(_) => None,
    })
}

fn row_near(lines: &[Line], from: usize, down: bool, column: usize) -> Option<usize> {
    let fits = |row: &usize| match &lines[*row] {
        Line::Items(items) => Some(items[column.min(items.len().saturating_sub(1))]),
        Line::Head(_) => None,
    };
    if down { (from..lines.len()).find_map(|row| fits(&row)) } else { (0..from).rev().find_map(|row| fits(&row)) }
}

fn moved(lines: &[Line], at: Option<usize>, key: &str) -> Option<usize> {
    let place = at.and_then(|at| found(lines, at));
    let count = lines.len();
    match (key, place) {
        ("home", _) | ("down", None) => row_near(lines, 0, true, 0),
        ("end", _) => row_near(lines, count, false, usize::MAX),
        ("up", None) => row_near(lines, count, false, 0),
        ("down", Some((row, column))) => {
            row_near(lines, row + 1, true, column).or_else(|| row_near(lines, 0, true, column))
        }
        ("up", Some((row, column))) => {
            row_near(lines, row, false, column).or_else(|| row_near(lines, count, false, column))
        }
        ("right" | "left", Some((row, column))) => {
            let Line::Items(items) = &lines[row] else { return None };
            let to = if key == "right" { column + 1 } else { column.checked_sub(1)? };
            items.get(to).copied()
        }
        _ => None,
    }
}

pub(super) struct Choices {
    told: Told,
    lines: Vec<Line>,
    at: Option<usize>,
    columns: usize,
    search: Option<Entity<InputState>>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    glide: Glide,
    inside: bool,
    tallest: f32,
    asking: Option<Task<()>>,
    _typing: Option<Subscription>,
}

impl Focusable for Choices {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.search {
            Some(search) => search.read(cx).presentation().focus_handle().clone(),
            None => self.focus.clone(),
        }
    }
}

impl Choices {
    fn new(told: Told, columns: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = told.searches().then(|| {
            let words = told.search_words.clone();
            cx.new(|cx| InputState::new(window, cx).placeholder(words))
        });
        let typing = search.as_ref().map(|search| {
            cx.subscribe_in(search, window, |choices, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => choices.typed(window, cx),
                InputEvent::PressEnter { .. } => choices.enter(window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            })
        });
        let scroll = UniformListScrollHandle::new();
        let base = scroll.0.borrow().base_handle.clone();
        let mut choices = Self {
            told,
            lines: Vec::new(),
            at: None,
            columns,
            search,
            focus: cx.focus_handle(),
            glide: Glide::new(base, Axis::Vertical),
            inside: false,
            tallest: TALLEST,
            scroll,
            asking: None,
            _typing: typing,
        };
        choices.lay(cx);
        let first = choices.told.picked.first().cloned();
        let chosen = first.and_then(|value| choices.told.items.iter().position(|item| item.value == value));
        choices.at = chosen.filter(|_| !choices.told.many);
        if let Some((row, _)) = chosen.and_then(|at| found(&choices.lines, at)) {
            choices.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
        choices
    }

    pub fn inside(told: Told, wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let columns = columns_for(&told, wide);
        let mut choices = Self::new(told, columns, window, cx);
        choices.focus = choices.focus.clone().tab_stop(choices.search.is_none());
        choices.inside = true;
        choices
    }

    pub fn fit(&mut self, height: f32) {
        let search = if self.search.is_some() { TARGET + 4. } else { 0. };
        self.tallest = height - 2. * AROUND - search;
    }

    fn words(&self, cx: &App) -> SharedString {
        self.search.as_ref().map(|search| search.read(cx).value()).unwrap_or_default()
    }

    fn lay(&mut self, cx: &App) {
        let words = if self.told.typed.is_some() { SharedString::default() } else { self.words(cx) };
        self.lines = lines(&self.told.items, &self.told.popular, &self.told.title, &words, self.columns);
        self.at = self.at.filter(|at| found(&self.lines, *at).is_some());
    }

    pub fn tell(&mut self, told: Told, cx: &mut Context<Self>) {
        if !self.told.same(&told) {
            let kept = self.at.and_then(|at| self.told.items.get(at)).map(|item| item.value.clone());
            self.at = kept.and_then(|value| told.items.iter().position(|item| item.value == value));
            self.told = told;
            self.lay(cx);
            cx.notify();
        } else {
            self.told = told;
        }
    }

    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.at = None;
        cx.notify();
        let Some(typed) = self.told.typed.clone() else {
            self.lay(cx);
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            return;
        };
        let words = SharedString::from(self.words(cx).trim().to_string());
        self.asking = Some(cx.spawn_in(window, async move |_, cx| {
            cx.background_executor().timer(TYPING).await;
            cx.update(|window, cx| typed(words, window, cx)).ok();
        }));
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = !self.words(cx).trim().is_empty();
        let to = self.at.or_else(|| typed.then(|| moved(&self.lines, None, "home")).flatten());
        if let Some(at) = to {
            self.press(at, window, cx);
        }
    }

    fn press(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(value) = self.told.items.get(at).map(|item| item.value.clone()) else { return };
        self.at = Some(at);
        let on = self.told.picked.contains(&value);
        if self.told.many {
            let mut picked = self.told.picked.clone();
            if on {
                picked.retain(|other| *other != value)
            } else {
                picked.push(value)
            }
            self.pick(picked, false, window, cx);
        } else if on && !self.told.clears {
            self.pick(self.told.picked.clone(), true, window, cx);
        } else {
            self.pick(if on { Vec::new() } else { vec![value] }, true, window, cx);
        }
    }

    fn pick(&mut self, picked: Vec<SharedString>, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let moved = picked != self.told.picked;
        let close = close && !self.inside;
        self.told.picked = picked.clone();
        cx.notify();
        let change = self.told.change.clone().filter(|_| moved);
        window.defer(cx, move |window, cx| {
            if close {
                layers::close(window, cx);
            }
            if let Some(change) = change {
                change(picked, window, cx);
            }
        });
    }

    fn go(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(to) = moved(&self.lines, self.at, key) else { return false };
        self.at = Some(to);
        if let Some((row, _)) = found(&self.lines, to) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
        true
    }

    fn across(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.at.is_some() && self.columns > 1 {
            self.go(key, cx);
            cx.stop_propagation();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() || event.keystroke.modifiers.modified() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let done = match key {
            "enter" | "space" => {
                if let Some(at) = self.at {
                    self.press(at, window, cx);
                }
                true
            }
            "up" | "down" | "left" | "right" | "home" | "end" => {
                self.go(key, cx);
                true
            }
            letter if letter.chars().count() == 1 => self.starting_with(letter, cx),
            _ => false,
        };
        if done {
            cx.stop_propagation();
        }
    }

    fn starting_with(&mut self, letter: &str, cx: &mut Context<Self>) -> bool {
        let count = self.told.items.len();
        let from = self.at.map_or(0, |at| at + 1);
        let fits = |at: &usize| self.told.items[*at].label.to_lowercase().starts_with(&letter.to_lowercase());
        let to = (from..count).chain(0..from.min(count)).find(fits);
        if let Some((row, _)) = to.and_then(|to| found(&self.lines, to)) {
            self.at = to;
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            cx.notify();
        }
        to.is_some()
    }

    fn row_height(&self) -> f32 {
        if self.told.items.iter().any(|item| !item.note.is_empty()) { NOTED } else { TARGET }
    }

    fn one(&self, at: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look::of(cx);
        let item = &self.told.items[at];
        let on = self.told.picked.contains(&item.value);
        let here = self.at == Some(at);
        let plain = look.plain && here;
        let ink = match (plain, on) {
            (true, _) => look.on_accent,
            (_, true) => look.accent_text,
            _ => look.text,
        };
        let sign = if self.told.many {
            div()
                .size(u(18.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(u(4.))
                .border_1()
                .border_color(if on { look.accent } else { look.edge })
                .when(on, |it| it.bg(look.accent).child(icon("check").size(u(14.)).text_color(look.on_accent)))
        } else {
            div().size(u(16.)).flex_none().when(on, |it| it.child(icon("check").size(u(16.)).text_color(ink)))
        };
        div()
            .id(("choice", at))
            .role(Role::ListBoxOption)
            .aria_label(item.label.clone())
            .aria_selected(on)
            .when(here, |row| row.aria_active_descendant())
            .flex_1()
            .min_w_0()
            .h_full()
            .px(u(12.))
            .flex()
            .items_center()
            .gap(u(10.))
            .rounded(u(8.))
            .cursor_pointer()
            .text_color(ink)
            .when(here, |row| row.bg(if look.plain { look.accent } else { look.control }))
            .on_mouse_move(cx.listener(move |choices, _, _, cx| {
                if choices.at != Some(at) {
                    choices.at = Some(at);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |choices, _, window, cx| choices.press(at, window, cx)))
            .child(sign)
            .child(div().flex_1().min_w_0().child(div().label_words().truncate().child(item.label.clone())).when(
                !item.note.is_empty(),
                |both| {
                    let quiet = if plain { look.on_accent } else { look.muted };
                    both.child(div().tiny_words().truncate().text_color(quiet).child(item.note.clone()))
                },
            ))
    }

    fn line(&self, row: usize, height: f32, cx: &mut Context<Self>) -> AnyElement {
        match &self.lines[row] {
            Line::Head(words) => div()
                .h(u(height))
                .px(u(12.))
                .pb(u(6.))
                .flex()
                .items_end()
                .tiny_words()
                .text_color(look::of(cx).muted)
                .child(words.clone())
                .into_any_element(),
            Line::Items(items) => div()
                .h(u(height))
                .w_full()
                .flex()
                .gap(u(4.))
                .children(items.iter().map(|at| self.one(*at, cx).test_support()))
                .children((items.len()..self.columns).map(|_| div().flex_1().min_w_0()))
                .into_any_element(),
        }
    }

    fn said(&self, cx: &App) -> Option<(SharedString, Option<Rc<dyn Fn(&mut Window, &mut App)>>)> {
        match &self.told.state {
            State::Say(words) => Some((words.clone(), None)),
            State::Failed(words, retry) => Some((words.clone(), Some(retry.clone()))),
            State::Ready if !self.lines.is_empty() => None,
            State::Ready if !self.told.nothing.is_empty() => Some((self.told.nothing.clone(), None)),
            State::Ready => Some((format!("Nothing matches “{}”.", self.words(cx).trim()).into(), None)),
        }
    }
}

impl Render for Choices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = look::of(cx).clone();
        let height = self.row_height();
        let list_height = (self.lines.len() as f32 * height).min(self.tallest);
        let tall = self.lines.len() as f32 * height > self.tallest;
        let title = self.told.title.clone();
        let none = self.told.picked.is_empty();
        let clear = (self.told.clears && !self.inside && (self.told.many || !none)).then(|| {
            button("clear-all", format!("Clear {}", title.to_lowercase()))
                .plain()
                .off(none.then(|| SharedString::from("Nothing picked")))
                .on_click(cx.listener(|choices, _, window, cx| {
                    let close = !choices.told.many;
                    choices.pick(Vec::new(), close, window, cx);
                }))
        });
        let said = self.said(cx);
        let list = said.is_none().then(|| {
            div()
                .id("choices")
                .role(Role::ListBox)
                .aria_label(title.clone())
                .relative()
                .h(u(list_height))
                .child(
                    uniform_list(
                        "rows",
                        self.lines.len(),
                        cx.processor(move |choices, range: std::ops::Range<usize>, _, cx| {
                            range.map(|row| choices.line(row, height, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full()
                    .when(tall, |list| list.pr(u(10.))),
                )
                .child(self.glide.wheel())
                .when(tall, |all| all.child(Scrollbar::vertical(&self.scroll)))
        });
        div()
            .id("choosing")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|choices, event, window, cx| choices.key(event, window, cx)))
            .capture_action(cx.listener(|choices, _: &MoveDown, _, cx| {
                choices.go("down", cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|choices, _: &MoveUp, _, cx| {
                choices.go("up", cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|choices, _: &MoveRight, _, cx| choices.across("right", cx)))
            .capture_action(cx.listener(|choices, _: &MoveLeft, _, cx| choices.across("left", cx)))
            .p(u(AROUND))
            .flex()
            .flex_col()
            .gap(u(4.))
            .children(
                self.search
                    .as_ref()
                    .map(|search| field("choice-search", search, self.told.search_words.clone()).search()),
            )
            .children(clear.map(|clear| div().flex().child(clear)))
            .children(said.map(|(words, retry)| {
                div()
                    .id("said")
                    .role(Role::Status)
                    .aria_label(words.clone())
                    .min_h(u(TARGET))
                    .px(u(12.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(u(8.))
                    .small_words()
                    .text_color(look.muted)
                    .child(words)
                    .children(
                        retry
                            .map(|retry| button("again", "Try again").on_click(move |_, window, cx| retry(window, cx))),
                    )
                    .test_support()
            }))
            .children(list)
    }
}

#[derive(Default)]
pub(super) struct Seat {
    place: Rc<Cell<Bounds<Pixels>>>,
    open: Option<(u64, WeakEntity<Choices>)>,
}

impl Seat {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn measure(&self) -> impl IntoElement + use<> {
        let place = self.place.clone();
        canvas(move |bounds, _, _| place.set(bounds), |_, _, _, _| {}).absolute().inset_0()
    }
}

pub(super) fn refresh(seat: &Entity<Seat>, told: &Told, window: &Window, cx: &mut App) {
    let open = seat.read(cx).open.as_ref().and_then(|(_, choices)| choices.upgrade());
    if let Some(choices) = open {
        let told = told.clone();
        window.defer(cx, move |_, cx| choices.update(cx, |choices, cx| choices.tell(told, cx)));
    }
}

pub(super) fn open(seat: &Entity<Seat>, told: Told, least: f32, window: &mut Window, cx: &mut App) {
    let place = seat.read(cx).place.get();
    let one = f32::from(window.rem_size()) / 16.;
    let columns = columns_for(&told, true);
    let usual = if columns > 1 { WIDE } else { NARROW };
    let width = usual.max(least).max(f32::from(place.size.width) / one);
    let title = told.title.clone();
    let choices = cx.new(|cx| Choices::new(told, columns, window, cx));
    let weak = choices.downgrade();
    let id = layers::panel(title, choices, At::Under(place), width, window, cx);
    seat.update(cx, |seat, cx| {
        seat.open = Some((id, weak));
        cx.notify();
    });
    let (seat, view) = (seat.clone(), seat.entity_id());
    let closed = move |_: &mut Window, cx: &mut App| {
        seat.update(cx, |seat, _| seat.open = None);
        cx.notify(view);
    };
    layers::when_closed(id, closed, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(names: &[&'static str]) -> Vec<Choice> {
        names.iter().map(|name| Choice::same(*name)).collect()
    }

    #[test]
    fn popular_ones_come_first_and_never_twice() {
        let all = items(&["Action", "Drama", "Magic", "Music"]);
        let shown = lines(&all, &["Magic".into(), "Gone".into()], "Tags", "", 2);
        assert_eq!(
            shown,
            [
                Line::Head("Popular".into()),
                Line::Items(vec![2]),
                Line::Head("All tags".into()),
                Line::Items(vec![0, 1]),
                Line::Items(vec![3]),
            ]
        );
    }

    #[test]
    fn typed_words_narrow_the_list_and_drop_the_headings() {
        let all = items(&["Action", "Drama", "Magic", "Music"]);
        assert_eq!(lines(&all, &["Magic".into()], "Tags", " M", 2), [Line::Items(vec![1, 2]), Line::Items(vec![3])]);
        assert!(lines(&all, &[], "Tags", "zz", 2).is_empty());
    }

    #[test]
    fn arrows_walk_the_grid_over_headings_and_round() {
        let all = items(&["A", "B", "C", "D", "E"]);
        let shown = lines(&all, &["E".into()], "Tags", "", 2);
        assert_eq!(moved(&shown, None, "down"), Some(4));
        assert_eq!(moved(&shown, Some(4), "down"), Some(0));
        assert_eq!(moved(&shown, Some(0), "right"), Some(1));
        assert_eq!(moved(&shown, Some(1), "down"), Some(3));
        assert_eq!(moved(&shown, Some(1), "right"), None);
        assert_eq!(moved(&shown, Some(0), "left"), None);
        assert_eq!(moved(&shown, Some(2), "down"), Some(4));
        assert_eq!(moved(&shown, Some(4), "up"), Some(2));
        assert_eq!(moved(&shown, Some(0), "end"), Some(3));
        assert_eq!(moved(&[], None, "down"), None);
    }

    #[test]
    fn search_starts_over_twelve_choices() {
        let mut told = Told::new("Genre".into());
        told.items = items(&["a"; 12]).into();
        assert!(!told.searches());
        told.items = items(&["a"; 13]).into();
        assert!(told.searches());
    }
}
